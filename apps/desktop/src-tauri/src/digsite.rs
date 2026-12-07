//! Dig Site commands: era scans on an open session (progress events, cancel),
//! saved era reports, and an offline synthetic demo.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use strata_eras::{
    DbScan, DetectParams, EraReport, ScanEvent, ScanOptions, ScanPhase, Sensitivity, ValueHasher,
};
use strata_pg_connector::explain::CostPolicy;
use strata_profiler::DiscoverOptions;
use strata_store::repo::{self, EraReportMeta};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

use crate::error::CmdError;
use crate::state::AppState;

#[derive(Debug, Default)]
pub struct DigState {
    scans: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sens {
    Conservative,
    Balanced,
    Sensitive,
}

impl From<Sens> for Sensitivity {
    fn from(s: Sens) -> Self {
        match s {
            Sens::Conservative => Sensitivity::Conservative,
            Sens::Balanced => Sensitivity::Balanced,
            Sens::Sensitive => Sensitivity::Sensitive,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ScanInput {
    session_id: String,
    /// Client-chosen id for progress events and cancel.
    scan_id: String,
    /// `schema.table`; empty = all ordinary tables.
    #[serde(default)]
    tables: Vec<String>,
    sensitivity: Sens,
    /// `schema.table` → axis column overrides.
    #[serde(default)]
    axis: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
struct Progress {
    scan_id: String,
    #[serde(flatten)]
    event: ScanEvent,
}

fn hasher() -> (ValueHasher, Option<String>) {
    match strata_store::secrets::value_hash_key().and_then(|k| ValueHasher::from_hex(&k)) {
        Some(h) => (h, None),
        None => (
            ValueHasher::ephemeral(),
            Some("no OS keychain: value hashes use a per-run key and cannot be compared with other runs".into()),
        ),
    }
}

/// Run an era scan on an open session. Never keeps value labels (reports are
/// saved for saved connections, and must hold hashes only).
#[tauri::command]
pub async fn era_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    dig: State<'_, DigState>,
    input: ScanInput,
) -> Result<EraReport, CmdError> {
    let s = {
        let sessions = state.sessions.lock().await;
        sessions
            .get(&input.session_id)
            .cloned()
            .ok_or_else(|| CmdError::NotFound("session closed".into()))?
    };
    let cancel = Arc::new(AtomicBool::new(false));
    dig.scans
        .lock()
        .await
        .insert(input.scan_id.clone(), cancel.clone());

    let emit_phase = |phase: ScanPhase| {
        let _ = app.emit(
            "era-progress",
            Progress {
                scan_id: input.scan_id.clone(),
                event: ScanEvent::Phase { phase },
            },
        );
    };
    let result = async {
        emit_phase(ScanPhase::Catalog);
        let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
        let opts = DbScan {
            scan: ScanOptions {
                params: DetectParams::for_sensitivity(input.sensitivity.into()),
                keep_labels: false,
                ..ScanOptions::default()
            },
            tables: input.tables.clone(),
            axis_overrides: input.axis.clone().into_iter().collect(),
            cost: CostPolicy::default(),
            source_label: format!("database {}", snap.database),
            fault_tolerance_us: None,
        };
        let (h, note) = hasher();
        let scan_id = input.scan_id.clone();
        let app2 = app.clone();
        let on_event = move |event: ScanEvent| {
            let _ = app2.emit(
                "era-progress",
                Progress {
                    scan_id: scan_id.clone(),
                    event,
                },
            );
        };
        let mut report =
            strata_eras::scan_database(&s.pool, &snap, &opts, &h, Some(cancel.clone()), &on_event)
                .await
                .map_err(|e| match e {
                    strata_eras::ErasError::Connector(c) => CmdError::Connector(c),
                    strata_eras::ErasError::Cancelled => CmdError::Invalid("scan cancelled".into()),
                    other => CmdError::Invalid(other.to_string()),
                })?;
        if let Some(n) = note {
            report.caveats.push(n);
        }
        if let Some(conn) = s.connection_id.clone() {
            emit_phase(ScanPhase::Save);
            let meta = EraReportMeta {
                id: blake3::hash(format!("{conn}{}", report.generated_at).as_bytes()).to_hex()
                    [..16]
                    .to_owned(),
                connection: conn,
                created_at: repo::now_unix(),
                sensitivity: format!("{:?}", report.options.params.sensitivity).to_lowercase(),
                tables: report.tables.len() as i64,
                boundaries: report
                    .tables
                    .iter()
                    .map(|t| t.boundaries.len() as i64)
                    .sum(),
                faults: report.faults.iter().filter(|f| f.is_fault).count() as i64,
            };
            let json =
                serde_json::to_string(&report).map_err(|e| CmdError::Internal(e.to_string()))?;
            let claims = report.claims.clone();
            let store = state.store.clone();
            tauri::async_runtime::spawn_blocking(move || {
                store.write(move |c| {
                    repo::insert_era_report(c, &meta, &json)?;
                    repo::insert_claims(c, &claims)?;
                    Ok(())
                })
            })
            .await
            .map_err(|e| CmdError::Internal(e.to_string()))??;
        }
        Ok::<_, CmdError>(report)
    }
    .await;
    dig.scans.lock().await.remove(&input.scan_id);
    result
}

#[tauri::command]
pub async fn era_cancel(dig: State<'_, DigState>, scan_id: String) -> Result<(), CmdError> {
    if let Some(c) = dig.scans.lock().await.get(&scan_id) {
        c.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// Saved reports for the session's saved connection (newest first).
#[tauri::command]
pub async fn era_reports(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<EraReportMeta>, CmdError> {
    let conn = {
        let sessions = state.sessions.lock().await;
        sessions
            .get(&session_id)
            .ok_or_else(|| CmdError::NotFound("session closed".into()))?
            .connection_id
            .clone()
    };
    let Some(conn) = conn else {
        return Ok(Vec::new());
    };
    let store = state.store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.read(move |c| repo::list_era_reports(c, &conn, 50))
    })
    .await
    .map_err(|e| CmdError::Internal(e.to_string()))?
    .map_err(CmdError::from)
}

#[tauri::command]
pub async fn era_report(state: State<'_, AppState>, id: String) -> Result<EraReport, CmdError> {
    let store = state.store.clone();
    let json = tauri::async_runtime::spawn_blocking(move || {
        store.read(move |c| repo::get_era_report_json(c, &id))
    })
    .await
    .map_err(|e| CmdError::Internal(e.to_string()))??
    .ok_or_else(|| CmdError::NotFound("report not found".into()))?;
    serde_json::from_str(&json).map_err(|e| CmdError::Internal(e.to_string()))
}

/// Synthetic demo: the fixture generator's XS data in memory, no database.
/// Labels are kept (the values are synthetic) and the report is never saved.
#[tauri::command]
pub async fn era_demo(
    app: AppHandle,
    sensitivity: Sens,
    seed: Option<u64>,
    scan_id: Option<String>,
) -> Result<EraReport, CmdError> {
    let seed = seed.unwrap_or(42);
    let handle = tauri::async_runtime::spawn(async move {
        let emit = move |event: ScanEvent| {
            if let Some(id) = &scan_id {
                let _ = app.emit(
                    "era-progress",
                    Progress {
                        scan_id: id.clone(),
                        event,
                    },
                );
            }
        };
        emit(ScanEvent::Phase {
            phase: ScanPhase::Catalog,
        });
        let (mut tables, _) =
            strata_eras::fixture::generate(seed, strata_fixtures::generate::Size::Xs)
                .map_err(CmdError::Invalid)?;
        let opts = ScanOptions {
            params: DetectParams::for_sensitivity(sensitivity.into()),
            keep_labels: true,
            ..ScanOptions::default()
        };
        let mut r = strata_eras::scan_fixture_with_events(
            &mut tables,
            &opts,
            &ValueHasher::ephemeral(),
            &emit,
        )
        .await
        .map_err(|e| CmdError::Invalid(e.to_string()))?;
        r.source =
            format!("synthetic demo (fixture generator seed {seed}, in memory, no database)");
        r.caveats.insert(
            0,
            "SYNTHETIC DATA: generated by the fixture generator, not read from any database."
                .into(),
        );
        Ok::<_, CmdError>(r)
    });
    handle
        .await
        .map_err(|e| CmdError::Internal(e.to_string()))?
}

/// The report as self-contained HTML.
#[tauri::command]
pub fn era_report_html(report: EraReport) -> String {
    strata_eras::report::html(&report)
}

/// Write the report as self-contained HTML to the user's Downloads folder
/// (home folder if there is none) and return the path. A new name is chosen
/// instead of overwriting an existing file. The report holds no row values.
#[tauri::command]
pub fn era_report_save(report: EraReport) -> Result<String, CmdError> {
    let dir = directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .map(std::path::Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .ok_or_else(|| CmdError::Internal("cannot find a Downloads or home folder".into()))?;
    let date: String = report
        .generated_at
        .chars()
        .take(10)
        .filter(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let mut path = dir.join(format!("strata-eras-{date}.html"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("strata-eras-{date}-{n}.html"));
        n += 1;
    }
    std::fs::write(&path, strata_eras::report::html(&report))
        .map_err(|e| CmdError::Internal(format!("could not write {}: {e}", path.display())))?;
    Ok(path.display().to_string())
}

#[derive(Debug, Deserialize)]
pub struct RevealInput {
    session_id: String,
    /// `schema.table` as in the report.
    table: String,
    column: String,
    kind: strata_eras::summary::ColKind,
    axis: strata_eras::axis::Axis,
    /// Axis ranges to read (the windows around the change).
    ranges: Vec<(i64, i64)>,
    /// `#xxxxxxxx` labels from the report.
    labels: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RevealOut {
    /// Label → real value, for the screen only.
    values: HashMap<String, String>,
    /// False when the values cannot be matched (no keychain key).
    available: bool,
}

/// Show the real values behind a change's value hashes. Reads the rows
/// around the change live; nothing is stored.
#[tauri::command]
pub async fn era_reveal(
    state: State<'_, AppState>,
    input: RevealInput,
) -> Result<RevealOut, CmdError> {
    let (h, warn) = hasher();
    if warn.is_some() {
        return Ok(RevealOut {
            values: HashMap::new(),
            available: false,
        });
    }
    let s = state
        .sessions
        .lock()
        .await
        .get(&input.session_id)
        .cloned()
        .ok_or_else(|| CmdError::NotFound("session closed".into()))?;
    let (schema, table) = input
        .table
        .split_once('.')
        .ok_or_else(|| CmdError::Invalid(format!("not a schema.table name: {}", input.table)))?;
    let spec = strata_eras::summary::ColumnSpec {
        name: input.column.clone(),
        kind: input.kind,
    };
    let values = strata_eras::pg::reveal_values(
        &s.pool,
        (schema, table),
        &input.axis,
        &spec,
        &input.ranges,
        &h,
        &input.labels,
    )
    .await
    .map_err(|e| CmdError::Invalid(e.to_string()))?;
    Ok(RevealOut {
        values,
        available: true,
    })
}
