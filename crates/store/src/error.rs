use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization: {0}")]
    Json(#[from] serde_json::Error),
    #[error("store configuration: {0}")]
    Config(String),
    #[error(
        "store schema version {found} is newer than this build supports ({supported}); \
         upgrade StrataDB"
    )]
    NewerSchema { found: i64, supported: i64 },
    #[error("writer thread has stopped")]
    WriterGone,
    #[error("not found: {0}")]
    NotFound(String),
}
