use thiserror::Error;

use crate::guard::GuardError;

/// Errors from the read-only connector.
#[derive(Debug, Error)]
pub enum ConnectorError {
    #[error("SQL guard rejected a statement: {0}")]
    Guard(#[from] GuardError),

    #[error("invalid configuration: {0}")]
    Config(String),

    #[error(
        "the session is not read-only ({setting} = {value}); refusing to continue. \
         This should never happen: please report it"
    )]
    NotReadOnly {
        setting: &'static str,
        value: String,
    },

    #[error("the server rejected a write (SQLSTATE 25006): {0}")]
    WriteRejectedByServer(String),

    #[error("query refused by cost guard: {reason}")]
    CostGuard { reason: String },

    #[error("query cancelled by statement_timeout")]
    Timeout,

    #[error("could not obtain a lock within lock_timeout")]
    LockTimeout,

    #[error("unexpected result shape: {0}")]
    Decode(String),

    #[error("database error: {0}")]
    Database(sqlx::Error),
}

impl From<sqlx::Error> for ConnectorError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            match db.code().as_deref() {
                Some("25006") => return ConnectorError::WriteRejectedByServer(db.message().into()),
                Some("57014") => return ConnectorError::Timeout,
                Some("55P03") => return ConnectorError::LockTimeout,
                _ => {}
            }
        }
        ConnectorError::Database(e)
    }
}
