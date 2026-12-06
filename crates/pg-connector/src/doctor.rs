//! Safety report: which read-only layers are active for this connection.

use serde::{Deserialize, Serialize};
use sqlx::Row;
use stratadb_core::{Claim, ClaimBuilder, ClaimKind, Evidence, Subject};

use crate::ConnectorError;
use crate::query::GuardedQuery;
use crate::session::ReadOnlyPool;

/// Minimum PostgreSQL version that is tested (ADR-0012).
pub const MIN_SUPPORTED_VERSION_NUM: i32 = 140000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum LayerState {
    On,
    Warn,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerStatus {
    pub layer: String,
    pub state: LayerState,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyReport {
    pub database: String,
    pub role: String,
    pub server_version: String,
    pub server_version_num: i32,
    pub in_recovery: bool,
    pub track_commit_timestamp: bool,
    pub layers: Vec<LayerStatus>,
    /// Up to 20 tables the role could write to (names only).
    pub writable_tables_sample: Vec<String>,
    pub warnings: Vec<String>,
    pub claims: Vec<Claim>,
}

impl SafetyReport {
    /// True when every layer is ON.
    pub fn all_on(&self) -> bool {
        self.layers.iter().all(|l| l.state == LayerState::On)
    }
}

const Q_SETTINGS: &str = "SELECT current_database()::text AS db, current_user::text AS role, \
    current_setting('server_version') AS version, \
    current_setting('server_version_num')::int AS version_num, \
    pg_is_in_recovery() AS in_recovery, \
    current_setting('transaction_read_only') AS tro, \
    current_setting('default_transaction_read_only') AS dtro, \
    current_setting('statement_timeout') AS st, \
    current_setting('lock_timeout') AS lt, \
    current_setting('idle_in_transaction_session_timeout') AS iit, \
    current_setting('track_commit_timestamp') AS tct";

const Q_ROLE: &str = "SELECT rolsuper, rolcreatedb, rolcreaterole, rolreplication, rolbypassrls \
    FROM pg_catalog.pg_roles WHERE rolname = current_user";

const Q_WRITABLE: &str = "SELECT n.nspname || '.' || c.relname AS t \
    FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
    WHERE c.relkind IN ('r', 'p') \
      AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
      AND n.nspname NOT LIKE 'pg\\_toast%' \
      AND has_table_privilege(c.oid, 'INSERT, UPDATE, DELETE, TRUNCATE') \
    ORDER BY 1 LIMIT 20";

/// All statements used by the doctor, for guard tests.
pub const DOCTOR_QUERIES: [&str; 3] = [Q_SETTINGS, Q_ROLE, Q_WRITABLE];

fn layer(layer: &str, ok: bool, on: String, warn: String) -> LayerStatus {
    LayerStatus {
        layer: layer.to_owned(),
        state: if ok { LayerState::On } else { LayerState::Warn },
        detail: if ok { on } else { warn },
    }
}

fn fact(id: &str, d: impl Into<String>) -> Evidence {
    Evidence::CatalogFact {
        query_id: id.to_owned(),
        description: d.into(),
    }
}

pub async fn doctor(pool: &ReadOnlyPool) -> Result<SafetyReport, ConnectorError> {
    let mut tx = pool.begin().await?;
    let s = tx
        .fetch_one(&GuardedQuery::new("doctor.settings", Q_SETTINGS)?)
        .await?;
    let r = tx
        .fetch_optional(&GuardedQuery::new("doctor.role", Q_ROLE)?)
        .await?;
    let w = tx
        .fetch_all(&GuardedQuery::new("doctor.writable", Q_WRITABLE)?)
        .await?;
    tx.finish().await?;

    let get = |name: &str| -> Result<String, ConnectorError> {
        s.try_get::<String, _>(name)
            .map_err(|e| ConnectorError::Decode(e.to_string()))
    };
    let database = get("db")?;
    let role = get("role")?;
    let version = get("version")?;
    let version_num: i32 = s
        .try_get("version_num")
        .map_err(|e| ConnectorError::Decode(e.to_string()))?;
    let in_recovery: bool = s
        .try_get("in_recovery")
        .map_err(|e| ConnectorError::Decode(e.to_string()))?;
    let tro = get("tro")?;
    let dtro = get("dtro")?;
    let st = get("st")?;
    let lt = get("lt")?;
    let iit = get("iit")?;
    let tct = get("tct")?;

    let flag = |n: &str| {
        r.as_ref()
            .and_then(|row| row.try_get::<bool, _>(n).ok())
            .unwrap_or(false)
    };
    let superuser = flag("rolsuper");
    let writable: Vec<String> = w
        .iter()
        .filter_map(|row| row.try_get::<String, _>("t").ok())
        .collect();

    let mut warnings = Vec::new();
    if version_num < MIN_SUPPORTED_VERSION_NUM {
        warnings.push(format!(
            "PostgreSQL {version} is older than 14; StrataDB is not tested on it (best effort)"
        ));
    }
    if !in_recovery {
        warnings.push(
            "Connected to a primary. A hot standby (replica) is recommended for investigation."
                .to_owned(),
        );
    }
    for (n, label) in [
        ("rolcreatedb", "CREATEDB"),
        ("rolcreaterole", "CREATEROLE"),
        ("rolreplication", "REPLICATION"),
        ("rolbypassrls", "BYPASSRLS"),
    ] {
        if flag(n) {
            warnings.push(format!(
                "Role {role} has {label}; a dedicated read-only role is recommended"
            ));
        }
    }

    let role_ok = !superuser && writable.is_empty();
    let layers = vec![
        layer(
            "1 role privileges",
            role_ok,
            "role is not superuser and has no write privileges on sampled tables".into(),
            if superuser {
                format!(
                    "role {role} is a SUPERUSER; use a dedicated read-only role (docs/security.md)"
                )
            } else {
                format!(
                    "role {role} can write to {} table(s) (sample: {}); use a dedicated read-only role",
                    writable.len(),
                    writable
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            },
        ),
        layer(
            "2 session default_transaction_read_only",
            dtro == "on",
            "on".into(),
            format!("is '{dtro}'"),
        ),
        layer(
            "3 transaction READ ONLY",
            tro == "on",
            "every unit of work runs in BEGIN … READ ONLY and ends in ROLLBACK".into(),
            format!("transaction_read_only is '{tro}'"),
        ),
        LayerStatus {
            layer: "4 SQL guard".into(),
            state: LayerState::On,
            detail: "single SELECT/EXPLAIN only, function allow-list, no locking clauses".into(),
        },
        layer(
            "5 timeouts",
            st != "0" && lt != "0" && iit != "0",
            format!("statement_timeout={st}, lock_timeout={lt}, idle_in_transaction={iit}"),
            format!("a timeout is disabled: statement_timeout={st}, lock_timeout={lt}, idle={iit}"),
        ),
    ];

    let db_subject = Subject::Database {
        name: database.clone(),
    };
    let mut claims = Vec::new();
    let build = |b: ClaimBuilder| b.build().map_err(|e| ConnectorError::Decode(e.to_string()));
    claims.push(build(
        ClaimBuilder::observed(ClaimKind::SessionReadOnly, db_subject.clone(), "doctor")
            .param("value", &tro)
            .evidence(fact(
                "doctor.settings",
                "current_setting('transaction_read_only')",
            )),
    )?);
    claims.push(build(
        ClaimBuilder::observed(ClaimKind::ServerRole, db_subject, "doctor")
            .param(
                "role",
                if in_recovery {
                    "hot standby"
                } else {
                    "primary"
                },
            )
            .evidence(fact("doctor.settings", "pg_is_in_recovery()")),
    )?);
    claims.push(build(
        ClaimBuilder::observed(
            ClaimKind::SettingValue,
            Subject::Setting {
                name: "track_commit_timestamp".into(),
            },
            "doctor",
        )
        .param("name", "track_commit_timestamp")
        .param("value", &tct)
        .evidence(fact(
            "doctor.settings",
            "current_setting('track_commit_timestamp')",
        )),
    )?);
    claims.push(build(
        ClaimBuilder::observed(
            ClaimKind::RolePrivilege,
            Subject::Role { name: role.clone() },
            "doctor",
        )
        .param("role", &role)
        .param(
            "privilege",
            if superuser {
                "is a superuser".to_owned()
            } else if writable.is_empty() {
                "has no write privileges on sampled tables".to_owned()
            } else {
                format!("can write to {} sampled table(s)", writable.len())
            },
        )
        .evidence(fact("doctor.role", "pg_roles"))
        .evidence(fact(
            "doctor.writable",
            "has_table_privilege over up to 20 tables",
        )),
    )?);

    Ok(SafetyReport {
        database,
        role,
        server_version: version,
        server_version_num: version_num,
        in_recovery,
        track_commit_timestamp: tct == "on",
        layers,
        writable_tables_sample: writable,
        warnings,
        claims,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_queries_pass_the_guard() {
        for q in DOCTOR_QUERIES {
            crate::guard::check(q).unwrap_or_else(|e| panic!("{e}: {q}"));
        }
    }
}
