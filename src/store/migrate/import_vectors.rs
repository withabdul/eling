use rusqlite::{params, Connection, Transaction};

use crate::core::error::Result;

use super::{rewrite_scope, MigrateDbReport};

struct SourceVectorRow {
    record_id: String,
    record_kind: String,
    scope_uri: String,
    model_name: String,
    dims: i64,
    vector: Vec<u8>,
    updated_at: String,
}

struct SourceChunkVectorRow {
    record_id: String,
    chunk_index: i64,
    record_kind: String,
    scope_uri: String,
    model_name: String,
    dims: i64,
    vector: Vec<u8>,
    is_user_chunk: i64,
    updated_at: String,
}

pub(super) fn import_entities(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt =
        src.prepare("SELECT id, name, entity_type, scope_uri, created_at FROM memory_entities")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    for row in rows {
        let (id, name, entity_type, raw_scope, created_at) = row?;
        let scope_uri = rewrite_scope(&raw_scope, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_entities (id, name, entity_type, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, entity_type, scope_uri, created_at],
        )?;
        report.imported_entities += inserted;
    }
    Ok(())
}

pub(super) fn import_links(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT id, source_id, target_id, relation, scope_uri, created_at FROM memory_links",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;
    for row in rows {
        let (id, source_id, target_id, relation, raw_scope, created_at) = row?;
        let scope_uri = rewrite_scope(&raw_scope, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, source_id, target_id, relation, scope_uri, created_at],
        )?;
        report.imported_links += inserted;
    }
    Ok(())
}

pub(super) fn import_vectors(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT record_id, record_kind, scope_uri, model_name, dims, vector, updated_at
         FROM memory_vectors",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceVectorRow {
            record_id: row.get(0)?,
            record_kind: row.get(1)?,
            scope_uri: row.get(2)?,
            model_name: row.get(3)?,
            dims: row.get(4)?,
            vector: row.get(5)?,
            updated_at: row.get(6)?,
        })
    })?;
    for row in rows {
        let vec_row = row?;
        let scope_uri = rewrite_scope(&vec_row.scope_uri, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_vectors (
                record_id, record_kind, scope_uri, model_name, dims, vector, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                vec_row.record_id,
                vec_row.record_kind,
                scope_uri,
                vec_row.model_name,
                vec_row.dims,
                vec_row.vector,
                vec_row.updated_at,
            ],
        )?;
        report.imported_vectors += inserted;
    }
    Ok(())
}

pub(super) fn import_chunk_vectors(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT record_id, chunk_index, record_kind, scope_uri, model_name, dims, vector, is_user_chunk, updated_at
         FROM memory_chunk_vectors",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceChunkVectorRow {
            record_id: row.get(0)?,
            chunk_index: row.get(1)?,
            record_kind: row.get(2)?,
            scope_uri: row.get(3)?,
            model_name: row.get(4)?,
            dims: row.get(5)?,
            vector: row.get(6)?,
            is_user_chunk: row.get(7)?,
            updated_at: row.get(8)?,
        })
    })?;
    for row in rows {
        let vec_row = row?;
        let scope_uri = rewrite_scope(&vec_row.scope_uri, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_chunk_vectors (
                record_id, chunk_index, record_kind, scope_uri, model_name, dims, vector, is_user_chunk, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                vec_row.record_id,
                vec_row.chunk_index,
                vec_row.record_kind,
                scope_uri,
                vec_row.model_name,
                vec_row.dims,
                vec_row.vector,
                vec_row.is_user_chunk,
                vec_row.updated_at,
            ],
        )?;
        report.imported_vectors += inserted;
    }
    Ok(())
}
