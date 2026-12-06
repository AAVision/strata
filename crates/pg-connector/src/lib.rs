//! Read-only PostgreSQL connection layer.
//!
//! Five independent layers keep StrataDB from writing to a target database
//! (`docs/security.md` §2):
//! 1. a recommended read-only role (checked by [`doctor`]);
//! 2. session startup parameters (`default_transaction_read_only=on`, timeouts);
//! 3. every unit of work in `BEGIN … READ ONLY` + `SET LOCAL` timeouts, ended by `ROLLBACK`;
//! 4. the parser-based [`guard`] with a function allow-list;
//! 5. no user-supplied SQL.
#![forbid(unsafe_code)]

pub mod config;
pub mod doctor;
pub mod error;
pub mod explain;
pub mod guard;
pub mod query;
pub mod session;
pub mod url;

pub use config::{ConnectionConfig, SessionLimits, SslMode};
pub use error::ConnectorError;
pub use query::{Bind, GuardedQuery};
pub use session::{ReadOnlyPool, ReadOnlyTxn};
pub use url::{ParsedUrl, UrlPreview, parse_postgres_url};

pub use sqlx::Row;
pub use sqlx::postgres::{PgConnectOptions, PgRow};

/// Decoding traits for reading columns from [`PgRow`] in downstream crates.
pub mod decode {
    pub use sqlx::{Decode, Postgres, Type};
}
