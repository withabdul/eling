use crate::core::domain::normalize_vector;
use crate::core::error::{ElingError, Result};

pub fn format_embedding_gemma_query(text: &str) -> String {
    format!("task: search result | query: {}", text.trim())
}

pub fn format_embedding_gemma_document(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.starts_with("title: ") && trimmed.contains(" | text: ") {
        trimmed.to_string()
    } else {
        format!("title: none | text: {trimmed}")
    }
}

pub fn format_embedding_gemma_titled_document(title: &str, text: &str) -> String {
    let clean_title = title.trim();
    let title_part = if clean_title.is_empty() {
        "none"
    } else {
        clean_title
    };
    format!("title: {title_part} | text: {}", text.trim())
}

pub(super) fn prepare_query_input(model: &str, text: &str) -> String {
    if model.to_lowercase().contains("gemma") {
        format_embedding_gemma_query(text)
    } else {
        text.trim().to_string()
    }
}

pub(super) fn prepare_document_inputs(model: &str, texts: &[String]) -> Vec<String> {
    if model.to_lowercase().contains("gemma") {
        texts
            .iter()
            .map(|t| format_embedding_gemma_document(t))
            .collect()
    } else {
        texts.to_vec()
    }
}

pub(super) fn finalize_embeddings(
    raw_vectors: Vec<Vec<f32>>,
    expected_len: usize,
    target_dims: Option<usize>,
) -> Vec<Option<Vec<f32>>> {
    let mut out = Vec::with_capacity(expected_len);
    for vec in raw_vectors.into_iter().take(expected_len) {
        out.push(Some(normalize_vector(&vec, target_dims)));
    }
    while out.len() < expected_len {
        out.push(None);
    }
    out
}

pub(super) fn handle_embed_http_error(
    provider: &str,
    err: ureq::Error,
    fail_open: bool,
    count: usize,
) -> Result<Vec<Option<Vec<f32>>>> {
    if fail_open {
        eprintln!(
            "eling warning: {provider} embedding request failed ({err}), continuing fail-open"
        );
        Ok(vec![None; count])
    } else {
        Err(ElingError::Http(err.to_string()))
    }
}

pub(super) fn handle_embed_parse_error(
    provider: &str,
    err: impl std::fmt::Display,
    fail_open: bool,
    count: usize,
) -> Result<Vec<Option<Vec<f32>>>> {
    if fail_open {
        eprintln!(
            "eling warning: {provider} embedding response parse failed ({err}), continuing fail-open"
        );
        Ok(vec![None; count])
    } else {
        Err(ElingError::Embedding(err.to_string()))
    }
}
