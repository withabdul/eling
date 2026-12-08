use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use eling::core::domain::{CandidateKind, ScopeUri};
use eling::core::error::Result;
use eling::http::embedder::Embedder;
use eling::store::{ChunkVectorEntry, MemoryStore};

use crate::dataset::truncate_utf8;
use crate::Args;

pub(crate) struct ChunkEmbedTarget {
    pub(crate) event_id: String,
    pub(crate) chunk_index: usize,
    pub(crate) is_user_chunk: bool,
    pub(crate) cache_key: String,
    pub(crate) text: String,
}

pub(crate) struct EmbedCache {
    memory: HashMap<String, Vec<f32>>,
    conn: Option<Connection>,
    pub(crate) hits: usize,
    pub(crate) misses: usize,
}

impl EmbedCache {
    pub(crate) fn open(path: Option<&Path>) -> Result<Self> {
        let conn = match path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent)?;
                    }
                }
                let db = Connection::open(p)?;
                db.execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = NORMAL;
                     CREATE TABLE IF NOT EXISTS embed_cache (
                         cache_key TEXT PRIMARY KEY,
                         vector BLOB NOT NULL
                     );",
                )?;
                Some(db)
            }
            None => None,
        };
        Ok(Self {
            memory: HashMap::new(),
            conn,
            hits: 0,
            misses: 0,
        })
    }

    pub(crate) fn get(&mut self, key: &str) -> Result<Option<Vec<f32>>> {
        if let Some(vec) = self.memory.get(key) {
            self.hits += 1;
            return Ok(Some(vec.clone()));
        }
        if let Some(ref conn) = self.conn {
            let blob: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT vector FROM embed_cache WHERE cache_key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(bytes) = blob {
                let vec = decode_f32_le(&bytes);
                self.memory.insert(key.to_string(), vec.clone());
                self.hits += 1;
                return Ok(Some(vec));
            }
        }
        self.misses += 1;
        Ok(None)
    }

    pub(crate) fn insert_batch(&mut self, entries: &[(String, Vec<f32>)]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        for (key, vec) in entries {
            self.memory.insert(key.clone(), vec.clone());
        }
        if let Some(ref conn) = self.conn {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO embed_cache (cache_key, vector) VALUES (?1, ?2)",
                )?;
                for (key, vec) in entries {
                    let bytes = encode_f32_le(vec);
                    stmt.execute(params![key, bytes])?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }
}

pub(crate) fn populate_chunk_embeddings(
    store: &MemoryStore,
    scope: &ScopeUri,
    embedder: &dyn Embedder,
    cache: &mut EmbedCache,
    targets: &[ChunkEmbedTarget],
    args: &Args,
) -> Result<()> {
    let mut resolved: HashMap<String, Vec<f32>> = HashMap::new();
    let mut missing: Vec<(String, String)> = Vec::new();
    let mut queued_keys: HashSet<String> = HashSet::new();

    for target in targets {
        if resolved.contains_key(&target.cache_key) {
            continue;
        }
        if let Some(vec) = cache.get(&target.cache_key)? {
            resolved.insert(target.cache_key.clone(), vec);
        } else if queued_keys.insert(target.cache_key.clone()) {
            missing.push((target.cache_key.clone(), target.text.clone()));
        }
    }

    missing.sort_by_key(|(_, text)| text.len());

    let mut new_entries: Vec<(String, Vec<f32>)> = Vec::new();
    let effective_batch = args.embed_batch_size.max(1);
    let char_budget = args.embed_batch_chars.max(2_000);
    let mut cursor = 0;

    while cursor < missing.len() {
        let mut batch_keys = Vec::new();
        let mut batch_texts = Vec::new();
        let mut batch_chars = 0usize;

        while cursor < missing.len() && batch_texts.len() < effective_batch {
            let next_len = missing[cursor].1.len();
            if !batch_texts.is_empty() && batch_chars + next_len > char_budget {
                break;
            }
            batch_chars += next_len;
            batch_keys.push(missing[cursor].0.clone());
            batch_texts.push(missing[cursor].1.clone());
            cursor += 1;
        }

        let vectors = embed_texts_resilient(embedder, &batch_texts)?;
        for (key, maybe_vec) in batch_keys.into_iter().zip(vectors) {
            if let Some(vec) = maybe_vec {
                resolved.insert(key.clone(), vec.clone());
                new_entries.push((key, vec));
            }
        }
    }

    cache.insert_batch(&new_entries)?;

    let model_name = embedder.model_name();
    let mut batch_entries: Vec<ChunkVectorEntry<'_>> = Vec::with_capacity(targets.len());
    for target in targets {
        if let Some(vec) = resolved.get(&target.cache_key) {
            batch_entries.push(ChunkVectorEntry {
                record_id: &target.event_id,
                chunk_index: target.chunk_index,
                record_kind: CandidateKind::RawEvent,
                scope_uri: scope,
                model_name,
                vector: vec.as_slice(),
                is_user_chunk: target.is_user_chunk,
            });
        }
    }
    store.upsert_chunk_vectors_batch(&batch_entries)?;
    Ok(())
}

fn embed_texts_resilient(
    embedder: &dyn Embedder,
    texts: &[String],
) -> Result<Vec<Option<Vec<f32>>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    match embedder.embed_documents(texts) {
        Ok(vecs) => Ok(vecs),
        Err(first_err) => {
            if texts.len() == 1 {
                let single = &texts[0];
                let fallback_chars = (single.chars().count() / 2).max(800);
                let shorter = truncate_utf8(single, fallback_chars).to_string();
                if shorter.len() < single.len() {
                    return embedder.embed_documents(&[shorter]);
                }
                return Err(first_err);
            }
            let mut out = Vec::with_capacity(texts.len());
            for text in texts {
                let mut single_res = embed_texts_resilient(embedder, std::slice::from_ref(text))?;
                out.push(single_res.pop().flatten());
            }
            Ok(out)
        }
    }
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn decode_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
