//! Séance commands: row biography on an open session, single-field reveal.
//! Row values reach the UI masked; a reveal fetches one field live and is
//! never stored.

use serde::Serialize;
use strata_eras::{EraReport, ValueHasher};
use strata_profiler::DiscoverOptions;
use strata_seance::{Biography, Request};
use strata_store::repo;
use tauri::State;

use crate::error::CmdError;
use crate::state::{AppState, Session};

async fn session(state: &State<'_, AppState>, id: &str) -> Result<Session, CmdError> {
    state
        .sessions
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| CmdError::NotFound("session closed".into()))
}

fn map(e: strata_seance::SeanceError) -> CmdError {
    match e {
        strata_seance::SeanceError::Connector(c) => CmdError::Connector(c),
        other => CmdError::Invalid(other.to_string()),
    }
}

#[derive(Debug, Serialize)]
pub struct SeanceTable {
    table: String,
    pk: Vec<String>,
    pk_types: Vec<String>,
    row_estimate: f64,
}

/// Tables that have a primary key (Séance needs one).
#[tauri::command]
pub async fn seance_tables(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<SeanceTable>, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    Ok(snap
        .tables
        .iter()
        .filter(|t| !t.primary_key.is_empty())
        .map(|t| SeanceTable {
            table: t.qualified_name(),
            pk: t.primary_key.clone(),
            pk_types: t
                .primary_key
                .iter()
                .map(|k| {
                    t.columns
                        .iter()
                        .find(|c| &c.name == k)
                        .map(|c| c.data_type.clone())
                        .unwrap_or_default()
                })
                .collect(),
            row_estimate: t.row_estimate,
        })
        .collect())
}

async fn latest_report(state: &State<'_, AppState>, conn: Option<String>) -> Option<EraReport> {
    let conn = conn?;
    let store = state.store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let metas = store
            .read(move |c| repo::list_era_reports(c, &conn, 1))
            .ok()?;
        let id = metas.first()?.id.clone();
        let json = store
            .read(move |c| repo::get_era_report_json(c, &id))
            .ok()??;
        serde_json::from_str(&json).ok()
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn seance_summon(
    state: State<'_, AppState>,
    logs: State<'_, crate::logs::LogsState>,
    session_id: String,
    table: String,
    pk: Vec<String>,
) -> Result<Biography, CmdError> {
    let s = session(&state, &session_id).await?;
    if pk.is_empty() || pk.iter().any(|v| v.len() > 1000) {
        return Err(CmdError::Invalid(
            "primary-key values must be given (each under 1000 characters)".into(),
        ));
    }
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    let report = latest_report(&state, s.connection_id.clone()).await;
    let hasher = strata_store::secrets::value_hash_key().and_then(|k| ValueHasher::from_hex(&k));
    let mut bio = strata_seance::summon(
        &s.pool,
        &snap,
        &Request::new(table.clone(), pk.clone()),
        report.as_ref(),
        hasher.as_ref(),
    )
    .await
    .map_err(map)?;
    // Also for rows that are not found: logs naming a missing row are evidence too.
    if let [key] = pk.as_slice() {
        let m = crate::evidence::mentions(&logs, &snap, &table, key).await;
        bio.attach_mentions(
            m,
            "entity id in open log result sets, mapped by foreign key or table name; long keys also by text",
        );
    }
    Ok(bio)
}

#[tauri::command]
pub async fn seance_reveal(
    state: State<'_, AppState>,
    session_id: String,
    table: String,
    pk: Vec<String>,
    column: String,
) -> Result<Option<String>, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    strata_seance::reveal(&s.pool, &snap, &table, &pk, &column)
        .await
        .map_err(map)
}

/// Health check of one row against its table (pg_stats) and common sense.
#[tauri::command]
pub async fn seance_checkup(
    state: State<'_, AppState>,
    session_id: String,
    table: String,
    pk: Vec<String>,
) -> Result<strata_seance::doctor::CheckUp, CmdError> {
    let s = session(&state, &session_id).await?;
    if pk.is_empty() || pk.iter().any(|v| v.len() > 1000) {
        return Err(CmdError::Invalid("primary-key values must be given".into()));
    }
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    strata_seance::doctor::checkup(&s.pool, &snap, &table, &pk)
        .await
        .map_err(map)
}

/// Find rows by any value, through indexed columns only.
#[tauri::command]
pub async fn seance_find(
    state: State<'_, AppState>,
    session_id: String,
    value: String,
) -> Result<strata_seance::find::FindResult, CmdError> {
    let s = session(&state, &session_id).await?;
    if value.len() > 500 {
        return Err(CmdError::Invalid(
            "the value is too long (500 characters at most)".into(),
        ));
    }
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    strata_seance::find::find(&s.pool, &snap, &value)
        .await
        .map_err(map)
}
