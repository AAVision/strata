use rusqlite::Connection;

use crate::StoreError;

/// Forward-only migrations, applied in order. Never edit a released migration.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_evidence_sources.sql"),
    include_str!("../migrations/0003_era_reports.sql"),
];

pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

pub(crate) fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL)")?;
    let current: Option<i64> =
        conn.query_row("SELECT max(version) FROM schema_version", [], |r| r.get(0))?;
    let current = current.unwrap_or(0);
    if current > i64::from(LATEST_VERSION) {
        return Err(StoreError::NewerSchema {
            found: current,
            supported: i64::from(LATEST_VERSION),
        });
    }
    let tx = conn.transaction()?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        tx.execute_batch(sql)?;
        tracing::info!(version = i + 1, "applied store migration");
    }
    tx.execute("DELETE FROM schema_version", [])?;
    tx.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        [LATEST_VERSION],
    )?;
    tx.commit()?;
    Ok(())
}
