use crate::core::chunking::chunk_event_for_embedding;
use crate::core::domain::{ActorRole, CandidateKind, ScopeUri};
use crate::core::error::Result;
use crate::http::embedder::{format_embedding_gemma_titled_document, Embedder};
use crate::store::{ChunkVectorEntry, MemoryStore};

use super::{ConsolidatorConfig, SleepReport, SLEEP_LEASE_KEY};

const MAX_CONSECUTIVE_EMBED_BATCH_FAILURES: usize = 2;

pub(super) fn backfill_vectors(
    store: &MemoryStore,
    embedder: &dyn Embedder,
    config: &ConsolidatorConfig,
    owner_pid: u32,
    report: &mut SleepReport,
) -> Result<()> {
    if config.reembed && embedder.model_name() != "none" {
        report.vectors_cleared = store.clear_all_vectors()?;
    }

    let embed_limit = if config.reembed {
        config.embed_batch_limit.max(10_000)
    } else {
        config.embed_batch_limit
    };
    let unembedded = store.list_unembedded_records(embed_limit)?;
    if unembedded.is_empty() || embedder.model_name() == "none" {
        return Ok(());
    }

    let request_batch_size = config.embed_request_batch_size.max(1);
    let is_gemma = embedder.model_name().to_lowercase().contains("gemma");
    let mut consecutive_failures = 0usize;

    for (batch_idx, batch) in unembedded.chunks(request_batch_size).enumerate() {
        if batch_idx > 0 {
            if let Err(err) = store.renew_lease(SLEEP_LEASE_KEY, owner_pid, config.lease_ttl_secs) {
                eprintln!("eling warning: failed to renew sleep lease: {err}");
            }
        }
        let texts: Vec<String> = batch.iter().map(|(_, _, _, t)| t.clone()).collect();
        let vectors = embedder.embed_documents(&texts)?;
        let mut batch_hits = 0usize;

        for ((record_id, kind, scope, raw_content), maybe_vec) in batch.iter().zip(vectors) {
            let Some(vec) = maybe_vec else {
                continue;
            };
            batch_hits += 1;
            match store.upsert_vector(record_id, *kind, scope, embedder.model_name(), &vec) {
                Ok(()) => report.vectors_backfilled += 1,
                Err(err) => {
                    eprintln!("eling warning: failed to store vector for {record_id}: {err}");
                }
            }
            if *kind == CandidateKind::RawEvent {
                backfill_raw_event_chunks(
                    store,
                    embedder,
                    record_id,
                    scope,
                    raw_content,
                    &vec,
                    request_batch_size,
                    is_gemma,
                )?;
            }
        }

        if batch_hits == 0 {
            consecutive_failures += 1;
            if consecutive_failures >= MAX_CONSECUTIVE_EMBED_BATCH_FAILURES {
                break;
            }
        } else {
            consecutive_failures = 0;
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn backfill_raw_event_chunks(
    store: &MemoryStore,
    embedder: &dyn Embedder,
    record_id: &str,
    scope: &ScopeUri,
    raw_content: &str,
    vec: &[f32],
    request_batch_size: usize,
    is_gemma: bool,
) -> Result<()> {
    let is_user_author = store.get_event(record_id)?.is_some_and(|e| {
        e.actor_role == ActorRole::User && !e.author_id.eq_ignore_ascii_case("session")
    });
    let chunks = chunk_event_for_embedding(raw_content);
    if chunks.len() > 1 {
        let chunk_inputs: Vec<String> = chunks
            .iter()
            .map(|c| {
                if is_gemma {
                    format_embedding_gemma_titled_document(&c.title, &c.text)
                } else {
                    c.text.clone()
                }
            })
            .collect();
        if let Ok(chunk_vecs) = embed_documents_chunked(embedder, &chunk_inputs, request_batch_size)
        {
            let pairs: Vec<(usize, bool, Vec<f32>)> = chunks
                .iter()
                .zip(chunk_vecs)
                .filter_map(|(c, v)| {
                    let is_user = c.is_user_digest || is_user_author;
                    v.map(|chunk_vec| (c.chunk_index, is_user, chunk_vec))
                })
                .collect();
            let entries: Vec<ChunkVectorEntry<'_>> = pairs
                .iter()
                .map(|(idx, is_user, chunk_vec)| ChunkVectorEntry {
                    record_id,
                    chunk_index: *idx,
                    record_kind: CandidateKind::RawEvent,
                    scope_uri: scope,
                    model_name: embedder.model_name(),
                    vector: chunk_vec.as_slice(),
                    is_user_chunk: *is_user,
                })
                .collect();
            if let Err(err) = store.upsert_chunk_vectors_batch(&entries) {
                eprintln!("eling warning: failed to store chunk vectors for {record_id}: {err}");
            }
        }
    } else if is_user_author {
        let entry = ChunkVectorEntry {
            record_id,
            chunk_index: 0,
            record_kind: CandidateKind::RawEvent,
            scope_uri: scope,
            model_name: embedder.model_name(),
            vector: vec,
            is_user_chunk: true,
        };
        if let Err(err) = store.upsert_chunk_vector(&entry) {
            eprintln!("eling warning: failed to store user chunk vector for {record_id}: {err}");
        }
    }
    Ok(())
}

fn embed_documents_chunked(
    embedder: &dyn Embedder,
    texts: &[String],
    batch_size: usize,
) -> Result<Vec<Option<Vec<f32>>>> {
    let mut out = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(batch_size.max(1)) {
        out.extend(embedder.embed_documents(chunk)?);
    }
    Ok(out)
}
