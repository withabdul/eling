mod entities;
mod fts;
mod query;
mod vector_index;
mod vector_store;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::core::domain::CandidateKind;

pub use query::{
    build_phrase_fts_query, build_safe_fts_query, extract_quoted_spans, is_retrieval_stopword,
};
pub(crate) use vector_index::decode_f32_le_bytes;
pub use vector_index::ScopedVectorIndex;
pub use vector_store::ChunkVectorEntry;

pub(super) fn update_top2(
    map: &mut HashMap<(String, CandidateKind), (f64, f64)>,
    key: (String, CandidateKind),
    score: f64,
) {
    let entry = map.entry(key).or_insert((0.0, 0.0));
    if score > entry.0 {
        entry.1 = entry.0;
        entry.0 = score;
    } else if score > entry.1 {
        entry.1 = score;
    }
}
