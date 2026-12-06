use std::collections::HashMap;

use stratadb_pg_connector::{ReadOnlyPool, SessionLimits};
use stratadb_store::Store;
use tokio::sync::Mutex;

/// An open read-only session against a target database.
#[derive(Debug, Clone)]
pub struct Session {
    pub pool: ReadOnlyPool,
    /// Saved-connection id, if the session came from a saved connection.
    pub connection_id: Option<String>,
}

#[derive(Debug)]
pub struct AppState {
    pub store: Store,
    pub limits: SessionLimits,
    pub sessions: Mutex<HashMap<String, Session>>,
}

impl AppState {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            limits: SessionLimits::default(),
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

/// Upper bound on simultaneously open sessions (each holds up to `max_connections`).
pub const MAX_SESSIONS: usize = 4;
