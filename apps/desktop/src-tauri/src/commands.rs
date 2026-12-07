//! Tauri commands. Inputs from the UI are untrusted: connection targets are
//! parsed strictly, passwords are wrapped in `SecretString` immediately and
//! only ever go to the OS keychain or the database driver.

use std::sync::atomic::{AtomicU64, Ordering};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use strata_core::Claim;
use strata_pg_connector::doctor::SafetyReport;
use strata_pg_connector::{ConnectionConfig, ReadOnlyPool, SslMode, UrlPreview};
use strata_profiler::{CatalogSnapshot, DiscoverOptions};
use strata_store::repo::{self, ConnectionRecord};
use strata_store::{Store, secrets};
use tauri::State;

use crate::error::CmdError;
use crate::state::{AppState, MAX_SESSIONS, Session};

const PHASE: &str = "2–4 + logs";

async fn blocking<R, F>(store: &Store, f: F) -> Result<R, CmdError>
where
    R: Send + 'static,
    F: FnOnce(&Store) -> Result<R, strata_store::StoreError> + Send + 'static,
{
    let s = store.clone();
    tauri::async_runtime::spawn_blocking(move || f(&s))
        .await
        .map_err(|e| CmdError::Internal(e.to_string()))?
        .map_err(CmdError::from)
}

fn new_id(seed: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let input = format!("{seed}:{n}:{}:{}", repo::now_unix(), std::process::id());
    blake3::hash(input.as_bytes()).to_hex()[..16].to_string()
}

// ---------------------------------------------------------------- app info

#[derive(Debug, Serialize)]
pub struct AppInfo {
    version: &'static str,
    phase: &'static str,
    store_path: String,
    /// Set when CloudWatch calls go to a local mock (STRATA_CW_ENDPOINT).
    cloudwatch_mock: Option<String>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        phase: PHASE,
        store_path: state.store.path().display().to_string(),
        cloudwatch_mock: crate::logs::mock_endpoint(),
    }
}

// ---------------------------------------------------------------- targets

/// How the user described a database: a URL, or individual fields.
#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Target {
    Url {
        url: String,
    },
    Fields {
        host: String,
        port: u16,
        dbname: String,
        user: String,
        sslmode: String,
        #[serde(default)]
        ssl_root_cert: Option<String>,
    },
}

fn resolve(target: Target) -> Result<(ConnectionConfig, Option<SecretString>), CmdError> {
    match target {
        Target::Url { url } => {
            let p = strata_pg_connector::parse_postgres_url(&url)?;
            Ok((p.config, p.password))
        }
        Target::Fields {
            host,
            port,
            dbname,
            user,
            sslmode,
            ssl_root_cert,
        } => {
            let host = host.trim().to_owned();
            let dbname = dbname.trim().to_owned();
            let user = user.trim().to_owned();
            if host.is_empty() || dbname.is_empty() || user.is_empty() {
                return Err(CmdError::Invalid(
                    "host, database and user are required".into(),
                ));
            }
            if port == 0 {
                return Err(CmdError::Invalid("port must be between 1 and 65535".into()));
            }
            let sslmode: SslMode = sslmode.parse()?;
            let ssl_root_cert = ssl_root_cert.filter(|s| !s.trim().is_empty());
            Ok((
                ConnectionConfig {
                    host,
                    port,
                    dbname,
                    user,
                    sslmode,
                    ssl_root_cert,
                },
                None,
            ))
        }
    }
}

fn secret(p: Option<String>) -> Option<SecretString> {
    p.filter(|s| !s.is_empty()).map(SecretString::from)
}

#[tauri::command]
pub fn preview_url(url: String) -> Result<UrlPreview, CmdError> {
    Ok(strata_pg_connector::url::preview(&url)?)
}

// ---------------------------------------------------------------- saved connections

#[derive(Debug, Serialize)]
pub struct ConnectionView {
    name: String,
    host: String,
    port: u16,
    dbname: String,
    user: String,
    sslmode: String,
    has_saved_password: bool,
    server: Option<String>,
}

impl From<ConnectionRecord> for ConnectionView {
    fn from(r: ConnectionRecord) -> Self {
        Self {
            name: r.name,
            host: r.host,
            port: r.port,
            dbname: r.dbname,
            user: r.username,
            sslmode: r.sslmode,
            has_saved_password: r.keyring_ref.is_some(),
            server: r.server_fingerprint,
        }
    }
}

#[tauri::command]
pub async fn list_connections(state: State<'_, AppState>) -> Result<Vec<ConnectionView>, CmdError> {
    let list = blocking(&state.store, |s| s.read(repo::list_connections)).await?;
    Ok(list.into_iter().map(ConnectionView::from).collect())
}

#[derive(Debug, Deserialize)]
pub struct SaveConnectionInput {
    name: String,
    target: Target,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    remember_password: bool,
}

#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    input: SaveConnectionInput,
) -> Result<ConnectionView, CmdError> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(CmdError::Invalid(
            "connection name must be 1–64 characters".into(),
        ));
    }
    let (cfg, url_password) = resolve(input.target)?;
    let password = secret(input.password).or(url_password);

    let lookup = name.clone();
    let existing = blocking(&state.store, move |s| {
        s.read(|c| repo::get_connection(c, &lookup))
    })
    .await?;
    let id = existing
        .as_ref()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| new_id(&name));

    let mut keyring_ref = None;
    if input.remember_password {
        if let Some(pw) = &password {
            if secrets::store(&id, pw.expose_secret()) {
                keyring_ref = Some(id.clone());
            } else {
                return Err(CmdError::Invalid(
                    "no OS keychain is available, so the password cannot be remembered. \
                     Save without 'remember password' and enter it when connecting."
                        .into(),
                ));
            }
        }
    } else if let Some(old) = existing.as_ref().and_then(|e| e.keyring_ref.clone()) {
        secrets::delete(&old);
    }

    let now = repo::now_unix();
    let rec = ConnectionRecord {
        id,
        name,
        host: cfg.host,
        port: cfg.port,
        dbname: cfg.dbname,
        username: cfg.user,
        sslmode: cfg.sslmode.as_str().to_owned(),
        ssl_root_cert: cfg.ssl_root_cert,
        keyring_ref,
        server_fingerprint: existing.as_ref().and_then(|e| e.server_fingerprint.clone()),
        created_at: existing.as_ref().map(|e| e.created_at).unwrap_or(now),
        updated_at: now,
    };
    let view = ConnectionView::from(rec.clone());
    blocking(&state.store, move |s| {
        s.write(move |c| repo::upsert_connection(c, &rec))
    })
    .await?;
    Ok(view)
}

#[tauri::command]
pub async fn delete_connection(state: State<'_, AppState>, name: String) -> Result<(), CmdError> {
    let n = name.clone();
    let rec = blocking(&state.store, move |s| {
        s.read(|c| repo::get_connection(c, &n))
    })
    .await?;
    let rec = rec.ok_or_else(|| CmdError::NotFound(format!("no connection named '{name}'")))?;
    if let Some(r) = &rec.keyring_ref {
        secrets::delete(r);
    }
    blocking(&state.store, move |s| {
        s.write(move |c| repo::delete_connection(c, &name))
    })
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- sessions

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectInput {
    /// A saved connection; password from the input, else the keychain, else pgpass/PGPASSWORD.
    Saved {
        name: String,
        #[serde(default)]
        password: Option<String>,
        /// The URL the user just typed, used only to take its password for this
        /// session (when the connection was saved without remembering it).
        #[serde(default)]
        url: Option<String>,
        /// Store `password` in the OS keychain once the connection succeeds,
        /// so this saved connection stops asking for it.
        #[serde(default)]
        remember: bool,
    },
    /// A one-off target (URL or fields). Nothing is saved.
    Adhoc {
        target: Target,
        #[serde(default)]
        password: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct SessionView {
    session_id: String,
    label: String,
    host: String,
    port: u16,
    dbname: String,
    user: String,
    saved: bool,
}

#[tauri::command]
pub async fn connect(
    state: State<'_, AppState>,
    input: ConnectInput,
) -> Result<SessionView, CmdError> {
    if state.sessions.lock().await.len() >= MAX_SESSIONS {
        return Err(CmdError::Invalid(format!(
            "at most {MAX_SESSIONS} sessions can be open; disconnect one first"
        )));
    }
    let mut remember_rec: Option<ConnectionRecord> = None;
    let (cfg, password, label, connection_id) = match input {
        ConnectInput::Saved {
            name,
            password,
            url,
            remember,
        } => {
            let url_pw = match url {
                Some(u) => strata_pg_connector::parse_postgres_url(&u)?.password,
                None => None,
            };
            let n = name.clone();
            let rec = blocking(&state.store, move |s| {
                s.read(|c| repo::get_connection(c, &n))
            })
            .await?
            .ok_or_else(|| CmdError::NotFound(format!("no connection named '{name}'")))?;
            let typed = secret(password);
            if remember && typed.is_some() {
                remember_rec = Some(rec.clone());
            }
            let pw = typed.or(url_pw).or_else(|| {
                rec.keyring_ref
                    .as_deref()
                    .and_then(secrets::load)
                    .map(SecretString::from)
            });
            let cfg = ConnectionConfig {
                host: rec.host.clone(),
                port: rec.port,
                dbname: rec.dbname.clone(),
                user: rec.username.clone(),
                sslmode: rec.sslmode.parse()?,
                ssl_root_cert: rec.ssl_root_cert.clone(),
            };
            (cfg, pw, rec.name.clone(), Some(rec.id))
        }
        ConnectInput::Adhoc { target, password } => {
            let (cfg, url_pw) = resolve(target)?;
            let pw = secret(password).or(url_pw);
            let label = format!("{}@{}/{}", cfg.user, cfg.host, cfg.dbname);
            (cfg, pw, label, None)
        }
    };
    let pool = ReadOnlyPool::connect(&cfg, password.as_ref(), state.limits).await?;
    // Remember only a password that just worked.
    if let (Some(mut rec), Some(pw)) = (remember_rec, password.as_ref())
        && secrets::store(&rec.id, pw.expose_secret())
    {
        rec.keyring_ref = Some(rec.id.clone());
        rec.updated_at = repo::now_unix();
        let _ = blocking(&state.store, move |s| {
            s.write(move |c| repo::upsert_connection(c, &rec))
        })
        .await;
    }
    drop(password);
    let session_id = new_id(&label);
    let view = SessionView {
        session_id: session_id.clone(),
        label: label.clone(),
        host: cfg.host.clone(),
        port: cfg.port,
        dbname: cfg.dbname.clone(),
        user: cfg.user.clone(),
        saved: connection_id.is_some(),
    };
    state.sessions.lock().await.insert(
        session_id,
        Session {
            pool,
            connection_id,
        },
    );
    Ok(view)
}

async fn session(state: &AppState, id: &str) -> Result<Session, CmdError> {
    state
        .sessions
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| CmdError::NotFound("session is closed; connect again".into()))
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, session_id: String) -> Result<(), CmdError> {
    let s = state.sessions.lock().await.remove(&session_id);
    if let Some(s) = s {
        s.pool.close().await;
    }
    Ok(())
}

// ---------------------------------------------------------------- engine calls

#[tauri::command]
pub async fn run_doctor(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<SafetyReport, CmdError> {
    let s = session(&state, &session_id).await?;
    let report = strata_pg_connector::doctor::doctor(&s.pool).await?;
    if let Some(id) = s.connection_id {
        let fp = format!("{}:{}", report.database, report.server_version_num);
        let claims = report.claims.clone();
        blocking(&state.store, move |st| {
            st.write(move |c| {
                repo::set_server_fingerprint(c, &id, &fp)?;
                repo::insert_claims(c, &claims)?;
                Ok(())
            })
        })
        .await?;
    }
    Ok(report)
}

#[derive(Debug, Serialize)]
pub struct SchemaView {
    snapshot: CatalogSnapshot,
    claims: Vec<Claim>,
    saved: bool,
}

#[tauri::command]
pub async fn discover_schema(
    state: State<'_, AppState>,
    session_id: String,
    max_tables: Option<i64>,
) -> Result<SchemaView, CmdError> {
    let s = session(&state, &session_id).await?;
    let max_tables = max_tables.unwrap_or(10_000).clamp(1, 100_000);
    let snapshot = strata_profiler::discover(&s.pool, DiscoverOptions { max_tables }).await?;
    let claims = snapshot.claims()?;
    let saved = s.connection_id.is_some();
    if let Some(id) = s.connection_id {
        let payload =
            serde_json::to_string(&snapshot).map_err(|e| CmdError::Internal(e.to_string()))?;
        let hash = snapshot.catalog_hash.clone();
        let cl = claims.clone();
        blocking(&state.store, move |st| {
            st.write(move |c| {
                repo::insert_schema_snapshot(c, &id, &hash, &payload)?;
                repo::insert_claims(c, &cl)?;
                Ok(())
            })
        })
        .await?;
    }
    Ok(SchemaView {
        snapshot,
        claims,
        saved,
    })
}

#[derive(Debug, Serialize)]
pub struct GuardResult {
    accepted: bool,
    reason: Option<String>,
}

/// Offline: checks a statement against the SQL guard. Nothing is executed.
#[tauri::command]
pub fn check_sql(sql: String) -> GuardResult {
    if sql.len() > 100_000 {
        return GuardResult {
            accepted: false,
            reason: Some("statement longer than 100 kB".into()),
        };
    }
    match strata_pg_connector::guard::check(&sql) {
        Ok(()) => GuardResult {
            accepted: true,
            reason: None,
        },
        Err(e) => GuardResult {
            accepted: false,
            reason: Some(e.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_target_validation() {
        let ok = resolve(Target::Fields {
            host: " localhost ".into(),
            port: 5432,
            dbname: "d".into(),
            user: "u".into(),
            sslmode: "disable".into(),
            ssl_root_cert: Some("  ".into()),
        })
        .expect("valid");
        assert_eq!(ok.0.host, "localhost");
        assert!(ok.0.ssl_root_cert.is_none());
        assert!(
            resolve(Target::Fields {
                host: "".into(),
                port: 5432,
                dbname: "d".into(),
                user: "u".into(),
                sslmode: "disable".into(),
                ssl_root_cert: None,
            })
            .is_err()
        );
        assert!(
            resolve(Target::Fields {
                host: "h".into(),
                port: 5432,
                dbname: "d".into(),
                user: "u".into(),
                sslmode: "nope".into(),
                ssl_root_cert: None,
            })
            .is_err()
        );
    }

    #[test]
    fn url_target_extracts_password() {
        let (cfg, pw) = resolve(Target::Url {
            url: "postgres://u:pw@h:1/d".into(),
        })
        .expect("ok");
        assert_eq!(cfg.port, 1);
        assert_eq!(
            pw.map(|p| p.expose_secret().to_owned()).as_deref(),
            Some("pw")
        );
    }

    #[test]
    fn input_json_shapes() {
        let i: ConnectInput = serde_json::from_str(
            r#"{"kind":"adhoc","target":{"mode":"url","url":"postgres://u@h/d"}}"#,
        )
        .expect("adhoc");
        assert!(matches!(i, ConnectInput::Adhoc { .. }));
        let i: ConnectInput =
            serde_json::from_str(r#"{"kind":"saved","name":"x","password":null}"#).expect("saved");
        assert!(matches!(i, ConnectInput::Saved { url: None, .. }));
        let i: ConnectInput = serde_json::from_str(
            r#"{"kind":"saved","name":"x","password":null,"url":"postgres://u:p@h/d"}"#,
        )
        .expect("saved with url");
        assert!(matches!(i, ConnectInput::Saved { url: Some(_), .. }));
    }

    #[test]
    fn guard_command() {
        assert!(check_sql("SELECT 1".into()).accepted);
        let r = check_sql("DROP TABLE t".into());
        assert!(!r.accepted && r.reason.is_some());
    }
}
