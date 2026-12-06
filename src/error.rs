use thiserror::Error;

#[derive(Debug, Error)]
pub enum ElingError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("http error: {0}")]
    Http(String),
    #[error("invalid scope uri: {0}")]
    InvalidScope(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("embedding error: {0}")]
    Embedding(String),
    #[error("consolidation error: {0}")]
    Consolidation(String),
}

pub type Result<T> = std::result::Result<T, ElingError>;
