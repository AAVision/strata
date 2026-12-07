//! Field migration commands (emails): discover, measure, self-check, plan,
//! export. All database access is read-only; the export writes SQL files for
//! the user to run, to their Downloads folder. Sample values are returned to
//! the screen and never stored.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use strata_migrate::discover::Discovery;
use strata_migrate::plan::{Action, Plan, PlanInput};
use strata_migrate::profile::{Profile, Sample};
use strata_migrate::selfcheck::SelfCheck;
use strata_migrate::{Category, Location, LowerMode, MigrateError};
use strata_profiler::{CatalogSnapshot, DiscoverOptions};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

use crate::error::CmdError;
use crate::state::{AppState, Session};

#[derive(Debug, Default)]
pub struct MigState {
    runs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Catalog snapshot per session, refreshed by each discovery.
    snaps: Mutex<HashMap<String, Arc<CatalogSnapshot>>>,
}

#[derive(Debug, Clone, Serialize)]
struct MigProgress {
    run_id: String,
    done: usize,
    total: usize,
    what: String,
}

async fn session(state: &State<'_, AppState>, id: &str) -> Result<Session, CmdError> {
    state
        .sessions
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| CmdError::NotFound("session closed".into()))
}

fn map(e: MigrateError) -> CmdError {
    match e {
        MigrateError::Connector(c) => CmdError::Connector(c),
        MigrateError::Cancelled => CmdError::Invalid("cancelled".into()),
        other => CmdError::Invalid(other.to_string()),
    }
}

async fn snapshot(
    mig: &State<'_, MigState>,
    s: &Session,
    session_id: &str,
    refresh: bool,
) -> Result<Arc<CatalogSnapshot>, CmdError> {
    if !refresh && let Some(sn) = mig.snaps.lock().await.get(session_id) {
        return Ok(sn.clone());
    }
    let sn = Arc::new(strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?);
    mig.snaps
        .lock()
        .await
        .insert(session_id.to_owned(), sn.clone());
    Ok(sn)
}

fn now_label() -> String {
    let us = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    strata_eras::axis::format_micros(us)
}

/// Find every place emails are stored (names, sampled values, JSON keys).
#[tauri::command]
pub async fn mig_discover(
    app: AppHandle,
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    run_id: String,
) -> Result<Discovery, CmdError> {
    let s = session(&state, &session_id).await?;
    let cancel = Arc::new(AtomicBool::new(false));
    mig.runs.lock().await.insert(run_id.clone(), cancel.clone());
    let result = async {
        let snap = snapshot(&mig, &s, &session_id, true).await?;
        let rid = run_id.clone();
        let on_progress = move |done: usize, total: usize, what: &str| {
            let _ = app.emit(
                "mig-progress",
                MigProgress {
                    run_id: rid.clone(),
                    done,
                    total,
                    what: what.to_owned(),
                },
            );
        };
        strata_migrate::discover::discover(&s.pool, &snap, Some(&cancel), &on_progress)
            .await
            .map_err(map)
    }
    .await;
    mig.runs.lock().await.remove(&run_id);
    result
}

#[tauri::command]
pub async fn mig_cancel(mig: State<'_, MigState>, run_id: String) -> Result<(), CmdError> {
    if let Some(c) = mig.runs.lock().await.get(&run_id) {
        c.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// Exact counts per category (one full read-only scan of the location).
#[tauri::command]
pub async fn mig_profile(
    state: State<'_, AppState>,
    session_id: String,
    location: Location,
    mode: LowerMode,
) -> Result<Profile, CmdError> {
    let s = session(&state, &session_id).await?;
    strata_migrate::profile::profile(&s.pool, &location, mode)
        .await
        .map_err(map)
}

/// Up to 8 example values of one category, for the screen only.
#[tauri::command]
pub async fn mig_samples(
    state: State<'_, AppState>,
    session_id: String,
    location: Location,
    mode: LowerMode,
    category: String,
) -> Result<Vec<Sample>, CmdError> {
    let s = session(&state, &session_id).await?;
    let cat = Category::parse(&category)
        .ok_or_else(|| CmdError::Invalid(format!("unknown category {category}")))?;
    strata_migrate::profile::samples(&s.pool, &location, mode, cat)
        .await
        .map_err(map)
}

/// Run the test addresses through PostgreSQL and Strata's rules; they must agree.
#[tauri::command]
pub async fn mig_selfcheck(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<SelfCheck, CmdError> {
    let s = session(&state, &session_id).await?;
    strata_migrate::selfcheck::run(&s.pool).await.map_err(map)
}

#[derive(Debug, Deserialize)]
pub struct SuggestInput {
    target: Location,
    sources: Vec<Location>,
}

#[derive(Debug, Serialize)]
pub struct Suggestion {
    location: String,
    action: Action,
    reason: String,
}

/// The action Strata suggests for each source, given the chosen target.
#[tauri::command]
pub async fn mig_suggest(
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    input: SuggestInput,
) -> Result<Vec<Suggestion>, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = snapshot(&mig, &s, &session_id, false).await?;
    Ok(input
        .sources
        .iter()
        .map(|l| {
            let (action, reason) = strata_migrate::plan::suggest_action(&snap, &input.target, l);
            Suggestion {
                location: l.id(),
                action,
                reason,
            }
        })
        .collect())
}

/// Build the plan: every number from read-only queries.
#[tauri::command]
pub async fn mig_plan(
    app: AppHandle,
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    run_id: String,
    input: PlanInput,
) -> Result<Plan, CmdError> {
    let s = session(&state, &session_id).await?;
    // Fresh catalog: the plan must match the schema as it is now.
    let snap = snapshot(&mig, &s, &session_id, true).await?;
    let on_progress = move |what: &str| {
        let _ = app.emit(
            "mig-progress",
            MigProgress {
                run_id: run_id.clone(),
                done: 0,
                total: 0,
                what: what.to_owned(),
            },
        );
    };
    strata_migrate::plan::preview(&s.pool, &snap, input, now_label(), &on_progress)
        .await
        .map_err(map)
}

/// Write the plan's files to a new folder in Downloads; returns the folder.
#[tauri::command]
pub fn mig_export(plan: Plan) -> Result<String, CmdError> {
    let base = directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .map(std::path::Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .ok_or_else(|| CmdError::Internal("cannot find a Downloads or home folder".into()))?;
    let id: String = plan
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let mut dir = base.join(format!("strata-email-migration-{id}"));
    let mut n = 2;
    while dir.exists() {
        dir = base.join(format!("strata-email-migration-{id}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| CmdError::Internal(format!("could not create {}: {e}", dir.display())))?;
    let s = strata_migrate::plan::scripts(&plan);
    for (name, text) in [
        ("README.md", &s.readme),
        ("1-dry-run.sql", &s.dry_run),
        ("2-migrate.sql", &s.migrate),
        ("3-rollback.sql", &s.rollback),
    ] {
        let p = dir.join(name);
        std::fs::write(&p, text)
            .map_err(|e| CmdError::Internal(format!("could not write {}: {e}", p.display())))?;
    }
    Ok(dir.display().to_string())
}

/// The plan's files as text, for the in-app preview.
#[tauri::command]
pub fn mig_scripts(plan: Plan) -> strata_migrate::plan::Scripts {
    strata_migrate::plan::scripts(&plan)
}

// ------------------------------------------------------- column spider ----

use strata_migrate::generic::{CopyAction, GenericInput, GenericPlan};
use strata_migrate::rules::Level;
use strata_migrate::spider::{SpiderEvent, SpiderOptions, SpiderReport};

#[derive(Debug, Serialize)]
pub struct PickColumn {
    location: Location,
    row_estimate: f64,
    is_key: bool,
}

/// Columns a spider can start from (text, numbers, UUIDs).
#[tauri::command]
pub async fn spider_columns(
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
) -> Result<Vec<PickColumn>, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = snapshot(&mig, &s, &session_id, true).await?;
    let mut out = Vec::new();
    for t in snap
        .tables
        .iter()
        .filter(|t| (t.kind == "r" || t.kind == "p") && !t.is_partition)
    {
        for c in t
            .columns
            .iter()
            .filter(|c| strata_migrate::spider::is_candidate_type(&c.data_type))
        {
            out.push(PickColumn {
                location: Location {
                    schema: t.schema.clone(),
                    table: t.name.clone(),
                    column: c.name.clone(),
                    json_path: Vec::new(),
                    data_type: c.data_type.clone(),
                },
                row_estimate: t.row_estimate,
                is_key: t.primary_key == [c.name.clone()],
            });
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
struct SpiderProgress {
    run_id: String,
    #[serde(flatten)]
    event: SpiderEvent,
}

/// Walk the whole database for copies of one column's values (read-only, exact).
#[tauri::command]
pub async fn spider_run(
    app: AppHandle,
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    run_id: String,
    original: Location,
    options: SpiderOptions,
) -> Result<SpiderReport, CmdError> {
    let s = session(&state, &session_id).await?;
    let cancel = Arc::new(AtomicBool::new(false));
    mig.runs.lock().await.insert(run_id.clone(), cancel.clone());
    let result = async {
        let snap = snapshot(&mig, &s, &session_id, true).await?;
        let rid = run_id.clone();
        let on_event = move |event: SpiderEvent| {
            let _ = app.emit(
                "spider-progress",
                SpiderProgress {
                    run_id: rid.clone(),
                    event,
                },
            );
        };
        strata_migrate::spider::run(
            &s.pool,
            &snap,
            &original,
            &options,
            now_label(),
            Some(&cancel),
            &on_event,
        )
        .await
        .map_err(map)
    }
    .await;
    mig.runs.lock().await.remove(&run_id);
    result
}

#[derive(Debug, Deserialize)]
pub struct SamplesInput {
    original: Location,
    copy: Location,
    /// A level (`spaces`, `case`, …) of the exact pass…
    level: Option<String>,
    /// …or a category of the own-row comparison (`different`, …).
    linked: Option<String>,
    timeout_secs: u64,
}

/// Example pairs (copy value → original value); screen only.
#[tauri::command]
pub async fn spider_samples(
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    input: SamplesInput,
) -> Result<Vec<(String, Option<String>)>, CmdError> {
    let s = session(&state, &session_id).await?;
    let t = std::time::Duration::from_secs(input.timeout_secs.max(1));
    if let Some(cat) = input.linked {
        let snap = snapshot(&mig, &s, &session_id, false).await?;
        return strata_migrate::spider::linked_samples(
            &s.pool,
            &snap,
            &input.original,
            &input.copy,
            &cat,
            t,
        )
        .await
        .map_err(map);
    }
    let lvl = input
        .level
        .as_deref()
        .and_then(Level::parse)
        .ok_or_else(|| CmdError::Invalid("unknown level".into()))?;
    strata_migrate::spider::samples(&s.pool, &input.original, &input.copy, lvl, t)
        .await
        .map_err(map)
}

#[derive(Debug, Deserialize)]
pub struct SuggestCopy {
    location: Location,
    linked: Option<strata_migrate::spider::LinkedCompare>,
}

#[derive(Debug, Deserialize)]
pub struct SpiderSuggestInput {
    original: Location,
    copies: Vec<SuggestCopy>,
}

#[derive(Debug, Serialize)]
pub struct CopySuggestion {
    location: String,
    action: CopyAction,
    reason: String,
}

#[tauri::command]
pub async fn spider_suggest(
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    input: SpiderSuggestInput,
) -> Result<Vec<CopySuggestion>, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = snapshot(&mig, &s, &session_id, false).await?;
    Ok(input
        .copies
        .iter()
        .map(|c| {
            let (action, reason) = strata_migrate::generic::suggest_with(
                &snap,
                &input.original,
                &c.location,
                c.linked.as_ref(),
            );
            CopySuggestion {
                location: c.location.id(),
                action,
                reason,
            }
        })
        .collect())
}

/// Build the plan that makes every copy agree with the original (read-only counts).
#[tauri::command]
pub async fn spider_plan(
    app: AppHandle,
    state: State<'_, AppState>,
    mig: State<'_, MigState>,
    session_id: String,
    run_id: String,
    input: GenericInput,
) -> Result<GenericPlan, CmdError> {
    let s = session(&state, &session_id).await?;
    let snap = snapshot(&mig, &s, &session_id, true).await?;
    let on_progress = move |what: &str| {
        let _ = app.emit(
            "mig-progress",
            MigProgress {
                run_id: run_id.clone(),
                done: 0,
                total: 0,
                what: what.to_owned(),
            },
        );
    };
    strata_migrate::generic::preview(&s.pool, &snap, input, now_label(), &on_progress)
        .await
        .map_err(map)
}

#[tauri::command]
pub fn spider_scripts(plan: GenericPlan) -> strata_migrate::plan::Scripts {
    strata_migrate::generic::scripts(&plan)
}

fn downloads() -> Result<std::path::PathBuf, CmdError> {
    directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .map(std::path::Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .ok_or_else(|| CmdError::Internal("cannot find a Downloads or home folder".into()))
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Write the plan's README and SQL files to a new folder in Downloads.
#[tauri::command]
pub fn spider_export(plan: GenericPlan) -> Result<String, CmdError> {
    let base = downloads()?;
    let stem = format!(
        "strata-migration-{}-{}",
        safe_name(&plan.input.original.column),
        safe_name(&plan.id)
    );
    let mut dir = base.join(&stem);
    let mut n = 2;
    while dir.exists() {
        dir = base.join(format!("{stem}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| CmdError::Internal(format!("could not create {}: {e}", dir.display())))?;
    let s = strata_migrate::generic::scripts(&plan);
    for (name, text) in [
        ("README.md", &s.readme),
        ("1-dry-run.sql", &s.dry_run),
        ("2-migrate.sql", &s.migrate),
        ("3-rollback.sql", &s.rollback),
    ] {
        let p = dir.join(name);
        std::fs::write(&p, text)
            .map_err(|e| CmdError::Internal(format!("could not write {}: {e}", p.display())))?;
    }
    Ok(dir.display().to_string())
}

/// Save the analysis as a self-contained HTML report in Downloads (counts only).
#[tauri::command]
pub fn spider_report_save(report: SpiderReport) -> Result<String, CmdError> {
    let base = downloads()?;
    let stem = format!(
        "strata-copies-of-{}-{}",
        safe_name(&report.original.table),
        safe_name(&report.original.column)
    );
    let mut p = base.join(format!("{stem}.html"));
    let mut n = 2;
    while p.exists() {
        p = base.join(format!("{stem}-{n}.html"));
        n += 1;
    }
    std::fs::write(&p, strata_migrate::report::html(&report))
        .map_err(|e| CmdError::Internal(format!("could not write {}: {e}", p.display())))?;
    Ok(p.display().to_string())
}
