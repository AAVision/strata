//! Typed repository functions. Each takes a `&Connection` so it can run inside
//! [`crate::Store::write`] or [`crate::Store::read`].

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use stratadb_core::{Claim, Status};

use crate::StoreError;

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A saved target-database connection. Never contains a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionRecord {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub username: String,
    pub sslmode: String,
    pub ssl_root_cert: Option<String>,
    /// Reference into the OS keychain (`service=stratadb, account=<this>`), if a secret is stored.
    pub keyring_ref: Option<String>,
    pub server_fingerprint: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn row_to_conn(r: &rusqlite::Row<'_>) -> rusqlite::Result<ConnectionRecord> {
    Ok(ConnectionRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        host: r.get(2)?,
        port: r.get(3)?,
        dbname: r.get(4)?,
        username: r.get(5)?,
        sslmode: r.get(6)?,
        ssl_root_cert: r.get(7)?,
        keyring_ref: r.get(8)?,
        server_fingerprint: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

const CONN_COLS: &str = "id, name, host, port, dbname, username, sslmode, ssl_root_cert, \
    keyring_ref, server_fingerprint, created_at, updated_at";

/// Insert or update by `name`.
pub fn upsert_connection(c: &Connection, rec: &ConnectionRecord) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO connections (id, name, host, port, dbname, username, sslmode, ssl_root_cert, \
           keyring_ref, server_fingerprint, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT(name) DO UPDATE SET host = excluded.host, port = excluded.port, \
           dbname = excluded.dbname, username = excluded.username, sslmode = excluded.sslmode, \
           ssl_root_cert = excluded.ssl_root_cert, keyring_ref = excluded.keyring_ref, \
           updated_at = excluded.updated_at",
        params![
            rec.id,
            rec.name,
            rec.host,
            rec.port,
            rec.dbname,
            rec.username,
            rec.sslmode,
            rec.ssl_root_cert,
            rec.keyring_ref,
            rec.server_fingerprint,
            rec.created_at,
            rec.updated_at
        ],
    )?;
    Ok(())
}

pub fn get_connection(c: &Connection, name: &str) -> Result<Option<ConnectionRecord>, StoreError> {
    Ok(c.query_row(
        &format!("SELECT {CONN_COLS} FROM connections WHERE name = ?1"),
        [name],
        row_to_conn,
    )
    .optional()?)
}

pub fn list_connections(c: &Connection) -> Result<Vec<ConnectionRecord>, StoreError> {
    let mut st = c.prepare(&format!(
        "SELECT {CONN_COLS} FROM connections ORDER BY name"
    ))?;
    let rows = st.query_map([], row_to_conn)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Returns true if a row was deleted.
pub fn delete_connection(c: &Connection, name: &str) -> Result<bool, StoreError> {
    Ok(c.execute("DELETE FROM connections WHERE name = ?1", [name])? > 0)
}

pub fn set_server_fingerprint(c: &Connection, id: &str, fp: &str) -> Result<(), StoreError> {
    c.execute(
        "UPDATE connections SET server_fingerprint = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, fp, now_unix()],
    )?;
    Ok(())
}

/// A stored catalog snapshot (metadata only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaSnapshot {
    pub id: i64,
    pub connection_id: String,
    pub taken_at: i64,
    pub catalog_hash: String,
    pub payload_json: String,
}

pub fn insert_schema_snapshot(
    c: &Connection,
    connection_id: &str,
    catalog_hash: &str,
    payload_json: &str,
) -> Result<i64, StoreError> {
    c.execute(
        "INSERT INTO schema_snapshots (connection_id, taken_at, catalog_hash, payload_json) \
         VALUES (?1, ?2, ?3, ?4)",
        params![connection_id, now_unix(), catalog_hash, payload_json],
    )?;
    Ok(c.last_insert_rowid())
}

pub fn latest_schema_snapshot(
    c: &Connection,
    connection_id: &str,
) -> Result<Option<SchemaSnapshot>, StoreError> {
    Ok(c.query_row(
        "SELECT id, connection_id, taken_at, catalog_hash, payload_json FROM schema_snapshots \
         WHERE connection_id = ?1 ORDER BY taken_at DESC, id DESC LIMIT 1",
        [connection_id],
        |r| {
            Ok(SchemaSnapshot {
                id: r.get(0)?,
                connection_id: r.get(1)?,
                taken_at: r.get(2)?,
                catalog_hash: r.get(3)?,
                payload_json: r.get(4)?,
            })
        },
    )
    .optional()?)
}

/// A configured evidence source (no secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRecord {
    pub id: String,
    pub name: String,
    pub source_type: String,
    pub config_json: String,
    pub enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

fn row_to_source(r: &rusqlite::Row<'_>) -> rusqlite::Result<SourceRecord> {
    Ok(SourceRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        source_type: r.get(2)?,
        config_json: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

const SOURCE_COLS: &str = "id, name, source_type, config_json, enabled, created_at, updated_at";

/// Insert or update by name.
pub fn upsert_source(c: &Connection, rec: &SourceRecord) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO evidence_sources (id, name, source_type, config_json, enabled, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(name) DO UPDATE SET source_type = excluded.source_type, \
           config_json = excluded.config_json, enabled = excluded.enabled, updated_at = excluded.updated_at",
        params![rec.id, rec.name, rec.source_type, rec.config_json, i64::from(rec.enabled), rec.created_at, rec.updated_at],
    )?;
    Ok(())
}

pub fn list_sources(c: &Connection, source_type: &str) -> Result<Vec<SourceRecord>, StoreError> {
    let mut st = c.prepare(&format!(
        "SELECT {SOURCE_COLS} FROM evidence_sources WHERE source_type = ?1 ORDER BY name"
    ))?;
    let rows = st.query_map([source_type], row_to_source)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_source(c: &Connection, name: &str) -> Result<Option<SourceRecord>, StoreError> {
    Ok(c.query_row(
        &format!("SELECT {SOURCE_COLS} FROM evidence_sources WHERE name = ?1"),
        [name],
        row_to_source,
    )
    .optional()?)
}

pub fn delete_source(c: &Connection, name: &str) -> Result<bool, StoreError> {
    Ok(c.execute("DELETE FROM evidence_sources WHERE name = ?1", [name])? > 0)
}

fn status_str(s: Status) -> &'static str {
    match s {
        Status::Observed => "OBSERVED",
        Status::Inferred => "INFERRED",
    }
}

/// Insert claims (idempotent: claims are content-addressed).
pub fn insert_claims(c: &Connection, claims: &[Claim]) -> Result<usize, StoreError> {
    let mut st = c.prepare_cached(
        "INSERT OR REPLACE INTO claims (id, kind, subject_json, status, confidence, statement, \
           evidence_json, caveats_json, produced_by, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    let now = now_unix();
    for cl in claims {
        st.execute(params![
            cl.id.as_str(),
            serde_json::to_value(cl.kind)?.as_str().unwrap_or_default(),
            serde_json::to_string(&cl.subject)?,
            status_str(cl.status),
            cl.confidence.value(),
            cl.statement,
            serde_json::to_string(&cl.evidence)?,
            serde_json::to_string(&cl.caveats)?,
            cl.produced_by,
            now
        ])?;
    }
    Ok(claims.len())
}

pub fn get_claim(c: &Connection, id: &str) -> Result<Option<Claim>, StoreError> {
    let row = c
        .query_row(
            "SELECT id, kind, subject_json, status, confidence, statement, evidence_json, \
               caveats_json, produced_by FROM claims WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((id, kind, subject, status, conf, statement, evidence, caveats, produced_by)) = row
    else {
        return Ok(None);
    };
    let claim = serde_json::from_value::<Claim>(serde_json::json!({
        "id": id,
        "kind": kind,
        "subject": serde_json::from_str::<serde_json::Value>(&subject)?,
        "status": status,
        "confidence": conf,
        "statement": statement,
        "evidence": serde_json::from_str::<serde_json::Value>(&evidence)?,
        "caveats": serde_json::from_str::<serde_json::Value>(&caveats)?,
        "produced_by": produced_by,
    }))?;
    Ok(Some(claim))
}

#[cfg(test)]
mod tests {
    use stratadb_core::{ClaimBuilder, ClaimKind, Evidence, Subject};

    use super::*;
    use crate::Store;

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().expect("tempdir");
        let s = Store::open(d.path().join("ws.db")).expect("open");
        (d, s)
    }

    fn rec(name: &str) -> ConnectionRecord {
        ConnectionRecord {
            id: format!("id-{name}"),
            name: name.into(),
            host: "localhost".into(),
            port: 5432,
            dbname: "app".into(),
            username: "ro".into(),
            sslmode: "prefer".into(),
            ssl_root_cert: None,
            keyring_ref: Some("kr-1".into()),
            server_fingerprint: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn connection_crud() {
        let (_d, s) = store();
        s.write(|c| upsert_connection(c, &rec("prod-replica")))
            .expect("insert");
        let mut changed = rec("prod-replica");
        changed.port = 6543;
        s.write(move |c| upsert_connection(c, &changed))
            .expect("update");
        let got = s
            .read(|c| get_connection(c, "prod-replica"))
            .expect("get")
            .expect("some");
        assert_eq!(got.port, 6543);
        assert_eq!(got.id, "id-prod-replica");
        assert_eq!(s.read(list_connections).expect("list").len(), 1);
        assert!(
            s.write(|c| delete_connection(c, "prod-replica"))
                .expect("delete")
        );
        assert!(
            s.read(|c| get_connection(c, "prod-replica"))
                .expect("get")
                .is_none()
        );
    }

    #[test]
    fn schema_snapshots_latest_wins() {
        let (_d, s) = store();
        s.write(|c| upsert_connection(c, &rec("a")))
            .expect("insert");
        s.write(|c| insert_schema_snapshot(c, "id-a", "h1", "{}"))
            .expect("s1");
        s.write(|c| insert_schema_snapshot(c, "id-a", "h2", "{\"x\":1}"))
            .expect("s2");
        let latest = s
            .read(|c| latest_schema_snapshot(c, "id-a"))
            .expect("read")
            .expect("some");
        assert_eq!(latest.catalog_hash, "h2");
    }

    #[test]
    fn source_crud() {
        let (_d, s) = store();
        let rec = SourceRecord {
            id: "s1".into(),
            name: "prod-logs".into(),
            source_type: "cloudwatch".into(),
            config_json: r#"{"profile":"ro","region":"eu-west-1"}"#.into(),
            enabled: true,
            created_at: 1,
            updated_at: 1,
        };
        let r2 = rec.clone();
        s.write(move |c| upsert_source(c, &r2)).expect("insert");
        assert_eq!(
            s.read(|c| list_sources(c, "cloudwatch"))
                .expect("list")
                .len(),
            1
        );
        assert_eq!(
            s.read(|c| get_source(c, "prod-logs")).expect("get"),
            Some(rec)
        );
        assert!(s.write(|c| delete_source(c, "prod-logs")).expect("del"));
        let bad = SourceRecord {
            name: "x".into(),
            id: "s2".into(),
            source_type: "nope".into(),
            config_json: "{}".into(),
            enabled: true,
            created_at: 1,
            updated_at: 1,
        };
        assert!(
            s.write(move |c| upsert_source(c, &bad)).is_err(),
            "unknown source type rejected by CHECK"
        );
    }

    #[test]
    fn claims_roundtrip() {
        let (_d, s) = store();
        let claim = ClaimBuilder::observed(
            ClaimKind::TableExists,
            Subject::Table {
                schema: "public".into(),
                table: "orders".into(),
            },
            "test",
        )
        .param("table", "public.orders")
        .param("rows", 10)
        .evidence(Evidence::CatalogFact {
            query_id: "q".into(),
            description: "pg_class".into(),
        })
        .build()
        .expect("claim");
        let c2 = claim.clone();
        s.write(move |c| insert_claims(c, std::slice::from_ref(&c2)))
            .expect("insert");
        let back = s
            .read(|c| get_claim(c, claim.id.as_str()))
            .expect("get")
            .expect("some");
        assert_eq!(back, claim);
    }
}

/// A saved era report (metadata; `report_json` is loaded on demand).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EraReportMeta {
    pub id: String,
    pub connection: String,
    pub created_at: i64,
    pub sensitivity: String,
    pub tables: i64,
    pub boundaries: i64,
    pub faults: i64,
}

#[allow(clippy::too_many_arguments)]
pub fn insert_era_report(
    c: &Connection,
    meta: &EraReportMeta,
    report_json: &str,
) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO era_reports (id, connection, created_at, sensitivity, tables, boundaries, faults, report_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            meta.id,
            meta.connection,
            meta.created_at,
            meta.sensitivity,
            meta.tables,
            meta.boundaries,
            meta.faults,
            report_json
        ],
    )?;
    Ok(())
}

pub fn list_era_reports(
    c: &Connection,
    connection: &str,
    limit: i64,
) -> Result<Vec<EraReportMeta>, StoreError> {
    let mut st = c.prepare(
        "SELECT id, connection, created_at, sensitivity, tables, boundaries, faults FROM era_reports \
         WHERE connection = ?1 ORDER BY created_at DESC LIMIT ?2",
    )?;
    let rows = st.query_map(rusqlite::params![connection, limit], |r| {
        Ok(EraReportMeta {
            id: r.get(0)?,
            connection: r.get(1)?,
            created_at: r.get(2)?,
            sensitivity: r.get(3)?,
            tables: r.get(4)?,
            boundaries: r.get(5)?,
            faults: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_era_report_json(c: &Connection, id: &str) -> Result<Option<String>, StoreError> {
    use rusqlite::OptionalExtension;
    Ok(c.query_row(
        "SELECT report_json FROM era_reports WHERE id = ?1",
        [id],
        |r| r.get(0),
    )
    .optional()?)
}

pub fn delete_era_report(c: &Connection, id: &str) -> Result<bool, StoreError> {
    Ok(c.execute("DELETE FROM era_reports WHERE id = ?1", [id])? > 0)
}
