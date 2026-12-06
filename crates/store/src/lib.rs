//! Local SQLite metadata store.
//!
//! * WAL mode, one dedicated writer thread fed by a **bounded** channel; writes
//!   are batched into transactions with one savepoint per job, so a failing job
//!   never rolls back its neighbours (ADR-0003).
//! * Read-only connections for readers.
//! * Never stores raw row values (ADR-0004).
#![forbid(unsafe_code)]

mod error;
mod migrations;
pub mod repo;
pub mod secrets;
mod writer;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OpenFlags};

pub use error::StoreError;
pub use migrations::LATEST_VERSION;
pub use repo::{ConnectionRecord, SchemaSnapshot, SourceRecord};
use writer::Writer;

/// Maximum idle read connections kept open.
const MAX_IDLE_READERS: usize = 4;

/// Handle to the local store. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    path: PathBuf,
    writer: Writer,
    readers: Mutex<Vec<Connection>>,
}

/// Store tuning.
#[derive(Debug, Clone, Copy)]
pub struct StoreOptions {
    /// Capacity of the writer's bounded queue (backpressure beyond this).
    pub queue_capacity: usize,
    /// Maximum jobs folded into one transaction.
    pub max_batch: usize,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            queue_capacity: 1024,
            max_batch: 1000,
        }
    }
}

fn configure_writer(conn: &Connection) -> Result<(), StoreError> {
    let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::Config(format!(
            "could not enable WAL (got {mode})"
        )));
    }
    conn.execute_batch(
        "PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )?;
    Ok(())
}

/// Default store location, shared by the CLI and the desktop app.
/// macOS: `~/Library/Application Support/org.Strata.Strata/workspace.db`.
pub fn default_path() -> Option<PathBuf> {
    let new = directories::ProjectDirs::from("org", "Strata", "Strata")?
        .data_dir()
        .join("workspace.db");
    if !new.exists()
        && let Some(old) = directories::ProjectDirs::from("org", "StrataDB", "StrataDB")
            .map(|d| d.data_dir().join("workspace.db"))
        && old.exists()
    {
        migrate_legacy_store(&old, &new);
    }
    Some(new)
}

/// Copy a store created before the rename from StrataDB (the old files stay
/// where they are). Best effort: on failure a fresh store is created.
fn migrate_legacy_store(old: &Path, new: &Path) {
    let Some(dir) = new.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", old.display()));
        let to = PathBuf::from(format!("{}{suffix}", new.display()));
        if from.exists() && std::fs::copy(&from, &to).is_err() {
            tracing::warn!("could not copy legacy store file {}", from.display());
            let _ = std::fs::remove_file(&to);
            return;
        }
    }
    tracing::info!(
        "copied the StrataDB store from {} to {}",
        old.display(),
        new.display()
    );
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with(path, StoreOptions::default())
    }

    pub fn open_with(path: impl AsRef<Path>, opts: StoreOptions) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| StoreError::Config(format!("create {}: {e}", parent.display())))?;
        }
        let mut conn = Connection::open(&path)?;
        configure_writer(&conn)?;
        migrations::migrate(&mut conn)?;
        let writer = Writer::spawn(conn, opts)?;
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                writer,
                readers: Mutex::new(Vec::new()),
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Run `f` inside the writer's transaction (in its own savepoint). Blocks
    /// until the batch containing it commits. From async code, call this via
    /// `tokio::task::spawn_blocking`.
    pub fn write<R, F>(&self, f: F) -> Result<R, StoreError>
    where
        R: Send + 'static,
        F: FnOnce(&Connection) -> Result<R, StoreError> + Send + 'static,
    {
        self.inner.writer.submit(f)
    }

    /// Run `f` on a read-only connection.
    pub fn read<R, F>(&self, f: F) -> Result<R, StoreError>
    where
        F: FnOnce(&Connection) -> Result<R, StoreError>,
    {
        let conn = self.take_reader()?;
        let result = f(&conn);
        if let Ok(mut pool) = self.inner.readers.lock()
            && pool.len() < MAX_IDLE_READERS
        {
            pool.push(conn);
        }
        result
    }

    fn take_reader(&self) -> Result<Connection, StoreError> {
        if let Some(c) = self.inner.readers.lock().ok().and_then(|mut p| p.pop()) {
            return Ok(c);
        }
        let c = Connection::open_with_flags(
            &self.inner.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        c.execute_batch("PRAGMA busy_timeout=5000; PRAGMA query_only=ON;")?;
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path().join("ws.db")).expect("open");
        (dir, store)
    }

    #[test]
    fn opens_in_wal_mode_with_latest_schema() {
        let (_d, s) = temp_store();
        let (mode, version): (String, i64) = s
            .read(|c| {
                let m = c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
                let v = c.query_row("SELECT version FROM schema_version", [], |r| r.get(0))?;
                Ok((m, v))
            })
            .expect("read");
        assert_eq!(mode.to_lowercase(), "wal");
        assert_eq!(version, i64::from(LATEST_VERSION));
    }

    #[test]
    fn reopen_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("ws.db");
        drop(Store::open(&p).expect("first"));
        drop(Store::open(&p).expect("second"));
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("ws.db");
        {
            let s = Store::open(&p).expect("open");
            s.write(|c| {
                c.execute("UPDATE schema_version SET version = 9999", [])?;
                Ok(())
            })
            .expect("bump");
        }
        match Store::open(&p) {
            Err(StoreError::NewerSchema { found: 9999, .. }) => {}
            other => panic!("expected NewerSchema, got {other:?}"),
        }
    }

    #[test]
    fn readers_cannot_write() {
        let (_d, s) = temp_store();
        let r = s.read(|c| {
            c.execute("DELETE FROM claims", [])?;
            Ok(())
        });
        assert!(r.is_err());
    }

    #[test]
    fn failing_job_does_not_roll_back_neighbours() {
        let (_d, s) = temp_store();
        let s1 = s.clone();
        let s2 = s.clone();
        let t1 = std::thread::spawn(move || {
            s1.write(|c| {
                c.execute(
                    "INSERT INTO connections VALUES ('a','a','h',5432,'d','u','prefer',NULL,NULL,NULL,0,0)",
                    [],
                )?;
                Ok(())
            })
        });
        let t2 = std::thread::spawn(move || {
            s2.write(|c| {
                c.execute(
                    "INSERT INTO connections VALUES ('b','b','h',0,'d','u','prefer',NULL,NULL,NULL,0,0)",
                    [],
                )?; // violates CHECK (port)
                Ok(())
            })
        });
        assert!(t1.join().expect("join").is_ok());
        assert!(t2.join().expect("join").is_err());
        let n: i64 = s
            .read(|c| Ok(c.query_row("SELECT count(*) FROM connections", [], |r| r.get(0))?))
            .expect("count");
        assert_eq!(n, 1);
    }

    #[test]
    fn many_concurrent_writers_all_land() {
        let (_d, s) = temp_store();
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for i in 0..250 {
                        let id = format!("c{t}-{i}");
                        s.write(move |c| {
                            c.execute(
                                "INSERT INTO connections VALUES (?1,?1,'h',5432,'d','u','prefer',NULL,NULL,NULL,0,0)",
                                [&id],
                            )?;
                            Ok(())
                        })
                        .expect("write");
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("join");
        }
        let n: i64 = s
            .read(|c| Ok(c.query_row("SELECT count(*) FROM connections", [], |r| r.get(0))?))
            .expect("count");
        assert_eq!(n, 2000);
    }
}
