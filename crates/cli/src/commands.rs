use std::process::ExitCode;

use secrecy::{ExposeSecret, SecretString};
use stratadb_pg_connector::doctor::{LayerState, SafetyReport};
use stratadb_pg_connector::{ConnectionConfig, ReadOnlyPool, SessionLimits, SslMode};
use stratadb_profiler::DiscoverOptions;
use stratadb_store::Store;
use stratadb_store::repo::{self, ConnectionRecord};
use thiserror::Error;

use crate::credentials;

#[derive(Debug, Error)]
pub enum CliError {
    #[error("{0}")]
    Usage(String),
    #[error(transparent)]
    Store(#[from] stratadb_store::StoreError),
    #[error(transparent)]
    Connector(#[from] stratadb_pg_connector::ConnectorError),
    #[error(transparent)]
    Profiler(#[from] stratadb_profiler::ProfilerError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub fn guard(sql: &str) -> Result<ExitCode, CliError> {
    match stratadb_pg_connector::guard::check(sql) {
        Ok(()) => {
            println!("ACCEPTED: single read-only statement, all functions on the allow-list");
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            println!("REJECTED: {e}");
            Ok(ExitCode::from(2))
        }
    }
}

#[derive(Debug)]
pub struct NewConn {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub db: String,
    pub user: String,
    pub sslmode: String,
    pub ssl_root_cert: Option<String>,
}

fn new_id(name: &str) -> String {
    let seed = format!("{name}:{}:{}", repo::now_unix(), std::process::id());
    blake3::hash(seed.as_bytes()).to_hex()[..16].to_string()
}

/// Add a connection from a URL. The URL's password (if any) goes to the keychain.
pub fn conn_add_url(
    store: &Store,
    name: &str,
    url: &str,
    ask_password: bool,
) -> Result<ExitCode, CliError> {
    let parsed = stratadb_pg_connector::parse_postgres_url(url)?;
    let c = NewConn {
        name: name.to_owned(),
        host: parsed.config.host,
        port: parsed.config.port,
        db: parsed.config.dbname,
        user: parsed.config.user,
        sslmode: parsed.config.sslmode.as_str().to_owned(),
        ssl_root_cert: parsed.config.ssl_root_cert,
    };
    match parsed.password {
        Some(pw) => save_with_password(store, c, Some(pw)),
        None => conn_add(store, c, ask_password),
    }
}

pub fn conn_add(store: &Store, c: NewConn, ask_password: bool) -> Result<ExitCode, CliError> {
    let pw = if ask_password {
        let label = format!(
            "Password for {}@{}:{} (stored in the OS keychain): ",
            c.user, c.host, c.port
        );
        credentials::prompt(&label).map_err(CliError::Usage)?
    } else {
        None
    };
    save_with_password(store, c, pw)
}

fn save_with_password(
    store: &Store,
    c: NewConn,
    password: Option<SecretString>,
) -> Result<ExitCode, CliError> {
    c.sslmode.parse::<SslMode>()?;
    let existing = {
        let name = c.name.clone();
        store.read(move |conn| repo::get_connection(conn, &name))?
    };
    let id = existing
        .as_ref()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| new_id(&c.name));
    let created_at = existing
        .as_ref()
        .map(|e| e.created_at)
        .unwrap_or_else(repo::now_unix);

    let mut keyring_ref = None;
    if let Some(pw) = password {
        if stratadb_store::secrets::store(&id, pw.expose_secret()) {
            keyring_ref = Some(id.clone());
        } else {
            eprintln!(
                "warning: no OS keychain available; the password was NOT saved. \
                 You will be prompted each time (or set PGPASSWORD / use ~/.pgpass)."
            );
        }
    }

    let rec = ConnectionRecord {
        id,
        name: c.name.clone(),
        host: c.host,
        port: c.port,
        dbname: c.db,
        username: c.user,
        sslmode: c.sslmode,
        ssl_root_cert: c.ssl_root_cert,
        keyring_ref,
        server_fingerprint: existing.and_then(|e| e.server_fingerprint),
        created_at,
        updated_at: repo::now_unix(),
    };
    store.write(move |conn| repo::upsert_connection(conn, &rec))?;
    println!(
        "saved connection '{}' (no password is written to disk)",
        c.name
    );
    Ok(ExitCode::SUCCESS)
}

pub fn conn_list(store: &Store, json: bool) -> Result<ExitCode, CliError> {
    let list = store.read(repo::list_connections)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else if list.is_empty() {
        println!("no saved connections (add one with `stratadb conn add`)");
    } else {
        for r in list {
            println!(
                "{:<20} {}@{}:{}/{}  sslmode={}  password={}",
                r.name,
                r.username,
                r.host,
                r.port,
                r.dbname,
                r.sslmode,
                if r.keyring_ref.is_some() {
                    "keychain"
                } else {
                    "prompt/pgpass"
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn conn_remove(store: &Store, name: &str) -> Result<ExitCode, CliError> {
    let n = name.to_owned();
    let rec = store.read(move |c| repo::get_connection(c, &n))?;
    let Some(rec) = rec else {
        return Err(CliError::Usage(format!("no connection named '{name}'")));
    };
    if let Some(r) = &rec.keyring_ref {
        stratadb_store::secrets::delete(r);
    }
    let n = name.to_owned();
    store.write(move |c| repo::delete_connection(c, &n))?;
    println!("removed connection '{name}'");
    Ok(ExitCode::SUCCESS)
}

pub(crate) async fn open_pool(
    store: &Store,
    name: &str,
    limits: SessionLimits,
) -> Result<(ConnectionRecord, ReadOnlyPool), CliError> {
    let n = name.to_owned();
    let rec = store
        .read(move |c| repo::get_connection(c, &n))?
        .ok_or_else(|| {
            CliError::Usage(format!(
                "no connection named '{name}' (see `stratadb conn list`)"
            ))
        })?;
    let cfg = ConnectionConfig {
        host: rec.host.clone(),
        port: rec.port,
        dbname: rec.dbname.clone(),
        user: rec.username.clone(),
        sslmode: rec.sslmode.parse()?,
        ssl_root_cert: rec.ssl_root_cert.clone(),
    };
    let password: Option<SecretString> = match &rec.keyring_ref {
        Some(r) => stratadb_store::secrets::load(r).map(SecretString::from),
        None if std::env::var_os("PGPASSWORD").is_some() => None, // SQLx reads it
        None => credentials::prompt(&format!(
            "Password for {}@{} (empty = use ~/.pgpass): ",
            rec.username, rec.host
        ))
        .map_err(CliError::Usage)?,
    };
    let pool = ReadOnlyPool::connect(&cfg, password.as_ref(), limits).await?;
    Ok((rec, pool))
}

fn print_report(rec: &ConnectionRecord, r: &SafetyReport) {
    println!(
        "StrataDB safety report: {}@{}:{}/{}",
        r.role, rec.host, rec.port, r.database
    );
    println!(
        "PostgreSQL {} ({}), track_commit_timestamp={}",
        r.server_version,
        if r.in_recovery {
            "hot standby"
        } else {
            "primary"
        },
        if r.track_commit_timestamp {
            "on"
        } else {
            "off"
        }
    );
    println!();
    for l in &r.layers {
        let tag = match l.state {
            LayerState::On => "ON  ",
            LayerState::Warn => "WARN",
            LayerState::Off => "OFF ",
        };
        println!("  [{tag}] {:<42} {}", l.layer, l.detail);
    }
    if !r.warnings.is_empty() {
        println!("\nWarnings:");
        for w in &r.warnings {
            println!("  - {w}");
        }
    }
}

pub async fn doctor(
    store: &Store,
    name: &str,
    limits: SessionLimits,
    json: bool,
) -> Result<ExitCode, CliError> {
    let (rec, pool) = open_pool(store, name, limits).await?;
    let report = stratadb_pg_connector::doctor::doctor(&pool).await?;
    pool.close().await;
    let fp = format!("{}:{}", report.database, report.server_version_num);
    let id = rec.id.clone();
    store.write(move |c| repo::set_server_fingerprint(c, &id, &fp))?;
    let claims = report.claims.clone();
    store.write(move |c| repo::insert_claims(c, &claims))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_report(&rec, &report);
    }
    Ok(if report.all_on() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    })
}

pub async fn schema(
    store: &Store,
    name: &str,
    limits: SessionLimits,
    json: bool,
    save: bool,
    max_tables: i64,
) -> Result<ExitCode, CliError> {
    let (rec, pool) = open_pool(store, name, limits).await?;
    let snap = stratadb_profiler::discover(&pool, DiscoverOptions { max_tables }).await?;
    pool.close().await;
    if save {
        let payload = serde_json::to_string(&snap)?;
        let (id, hash) = (rec.id.clone(), snap.catalog_hash.clone());
        store.write(move |c| repo::insert_schema_snapshot(c, &id, &hash, &payload))?;
        let claims = snap.claims()?;
        store.write(move |c| repo::insert_claims(c, &claims))?;
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&snap)?);
    } else {
        println!(
            "{} tables in {} (catalog hash {}){}",
            snap.tables.len(),
            snap.database,
            snap.catalog_hash,
            if snap.truncated {
                " [TRUNCATED: raise --max-tables]"
            } else {
                ""
            }
        );
        println!(
            "{:<40} {:>14} {:>5} {:>4} {:>4} {:>11}",
            "table", "rows (est.)", "cols", "idx", "fks", "fk no index"
        );
        for t in &snap.tables {
            let unindexed = t
                .foreign_keys
                .iter()
                .filter(|f| !f.has_supporting_index)
                .count();
            let rows = if t.row_estimate < 0.0 {
                "never analyzed".to_owned()
            } else {
                format!("{:.0}", t.row_estimate)
            };
            println!(
                "{:<40} {:>14} {:>5} {:>4} {:>4} {:>11}",
                t.qualified_name(),
                rows,
                t.columns.len(),
                t.indexes.len(),
                t.foreign_keys.len(),
                unindexed
            );
        }
        if save {
            println!("\nsnapshot and claims saved to {}", store.path().display());
        }
    }
    Ok(ExitCode::SUCCESS)
}
