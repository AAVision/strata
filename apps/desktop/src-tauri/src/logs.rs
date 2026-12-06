//! CloudWatch viewer commands. Read-only AWS calls only (see
//! `strata_source_cloudwatch::api`). Results live in memory, bounded, and
//! everything sent to the UI is redacted unless the user reveals one event.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use strata_evidence_sources::redact::redact;
use strata_evidence_sources::{
    CommonFilter, Completeness, CostEstimate, EvidenceSource, Level, QueryRequest, QueryStats,
    TimeRange,
};
use strata_incidents::{Analysis, EventDetail, Page, PageFilter, ResultSet};
use strata_source_cloudwatch::api::Api;
use strata_source_cloudwatch::config::{CredentialMode, connect_with_keys, validate_config};
use strata_source_cloudwatch::keys::{self as cwkeys, AwsKeys, KeysPreview};
use strata_source_cloudwatch::{
    ClientOptions, CloudWatchSource, CwSourceConfig, Follower, InsightsPricing, InsightsResult,
    LogGroupInfo, Validation, discover, estimate_insights_cost, insights, profiles,
};
use strata_store::repo::{self, SourceRecord};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::error::CmdError;
use crate::state::AppState;

/// Upper bounds for the viewer (memory model: docs/performance.md §2).
pub const MAX_EVENTS: usize = 50_000;
pub const MAX_MESSAGE_BYTES_TOTAL: usize = 128 * 1024 * 1024;
pub const MAX_RESULT_SETS: usize = 6;
pub const FOLLOW_MAX_EVENTS: usize = 20_000;
const FIRST_PAGE: usize = 200;

#[derive(Default)]
pub struct LogsState {
    clients: Mutex<HashMap<String, Api>>,
    results: Mutex<VecDeque<(String, Arc<RwLock<ResultSet>>)>>,
    cancels: Mutex<HashMap<String, CancellationToken>>,
    follows: Mutex<HashMap<String, (Follower, Api)>>,
    /// Pasted keys the user chose not to remember: memory only, gone when the app quits.
    session_keys: Mutex<HashMap<String, AwsKeys>>,
}

impl std::fmt::Debug for LogsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LogsState")
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn src_err(e: strata_evidence_sources::SourceError) -> CmdError {
    CmdError::Invalid(e.to_string())
}

async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> R + Send + 'static,
) -> Result<R, CmdError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CmdError::Internal(e.to_string()))
}

// ------------------------------------------------------------ sources

#[derive(Debug, Serialize)]
pub struct SourceView {
    name: String,
    profile: Option<String>,
    region: String,
    role_arn: Option<String>,
    credentials: CredentialMode,
}

impl From<CwSourceConfig> for SourceView {
    fn from(c: CwSourceConfig) -> Self {
        Self {
            name: c.name,
            profile: c.profile,
            region: c.region,
            role_arn: c.role_arn,
            credentials: c.credentials,
        }
    }
}

fn record_to_cfg(r: &SourceRecord) -> Result<CwSourceConfig, CmdError> {
    serde_json::from_str(&r.config_json)
        .map_err(|e| CmdError::Internal(format!("bad source config: {e}")))
}

#[tauri::command]
pub fn aws_profiles() -> Vec<String> {
    profiles::list_profiles()
}

#[tauri::command]
pub async fn cw_sources(state: State<'_, AppState>) -> Result<Vec<SourceView>, CmdError> {
    let store = state.store.clone();
    let recs = blocking(move || store.read(|c| repo::list_sources(c, "cloudwatch"))).await??;
    recs.iter()
        .map(|r| Ok(SourceView::from(record_to_cfg(r)?)))
        .collect()
}

/// How the user supplies credentials for a source.
#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CredsInput {
    /// Profiles / SSO / environment (the standard AWS chain).
    Chain,
    /// Pasted `export AWS_ACCESS_KEY_ID=…` lines.
    Keys { text: String, remember: bool },
}

#[derive(Debug, Deserialize)]
pub struct SaveSourceInput {
    name: String,
    profile: Option<String>,
    region: String,
    role_arn: Option<String>,
    credentials: CredsInput,
}

/// Parse pasted keys and show what was found (never the secret itself).
#[tauri::command]
pub fn cw_parse_keys(text: String) -> Result<KeysPreview, CmdError> {
    let (keys, region) = cwkeys::parse(&text).map_err(CmdError::Invalid)?;
    Ok(cwkeys::preview(&keys, region))
}

/// Store keys for a source: OS keychain if `remember`, else memory for this session.
async fn put_keys(
    logs: &LogsState,
    name: &str,
    keys: AwsKeys,
    remember: bool,
) -> Result<(), CmdError> {
    logs.session_keys.lock().await.remove(name);
    strata_store::secrets::delete_aws(name);
    if remember {
        if !strata_store::secrets::store_aws(name, &cwkeys::to_keychain_json(&keys)) {
            return Err(CmdError::Invalid(
                "no OS keychain is available, so the keys cannot be remembered; untick \"remember\" to use them for this session only".into(),
            ));
        }
    } else {
        logs.session_keys.lock().await.insert(name.to_owned(), keys);
    }
    logs.clients.lock().await.remove(name);
    Ok(())
}

async fn get_keys(logs: &LogsState, name: &str) -> Option<AwsKeys> {
    if let Some(k) = logs.session_keys.lock().await.get(name) {
        return Some(k.clone());
    }
    strata_store::secrets::load_aws(name).and_then(|j| cwkeys::from_keychain_json(&j))
}

/// Replace the pasted keys of an existing source (e.g. expired session token).
#[tauri::command]
pub async fn cw_source_set_keys(
    logs: State<'_, LogsState>,
    name: String,
    text: String,
    remember: bool,
) -> Result<KeysPreview, CmdError> {
    let (keys, region) = cwkeys::parse(&text).map_err(CmdError::Invalid)?;
    let preview = cwkeys::preview(&keys, region);
    put_keys(&logs, &name, keys, remember).await?;
    Ok(preview)
}

#[tauri::command]
pub async fn cw_source_save(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    input: SaveSourceInput,
) -> Result<SourceView, CmdError> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(CmdError::Invalid(
            "source name must be 1–64 characters".into(),
        ));
    }
    let clean = |s: Option<String>| s.map(|x| x.trim().to_owned()).filter(|x| !x.is_empty());
    let (mode, keys) = match input.credentials {
        CredsInput::Chain => (CredentialMode::Chain, None),
        CredsInput::Keys { text, remember } => {
            let (k, _) = cwkeys::parse(&text).map_err(CmdError::Invalid)?;
            (CredentialMode::PastedKeys, Some((k, remember)))
        }
    };
    let cfg = CwSourceConfig {
        name: name.clone(),
        profile: if mode == CredentialMode::PastedKeys {
            None
        } else {
            clean(input.profile)
        },
        region: input.region.trim().to_owned(),
        role_arn: clean(input.role_arn),
        credentials: mode,
    };
    validate_config(&cfg).map_err(CmdError::Invalid)?;
    match keys {
        Some((k, remember)) => put_keys(&logs, &name, k, remember).await?,
        None => {
            logs.session_keys.lock().await.remove(&name);
            strata_store::secrets::delete_aws(&name);
        }
    }
    let now = repo::now_unix();
    let rec = SourceRecord {
        id: format!(
            "cw-{}",
            blake3::hash(format!("{name}:{now}").as_bytes())
                .to_hex()
                .get(..12)
                .unwrap_or("0")
        ),
        name: name.clone(),
        source_type: "cloudwatch".into(),
        config_json: serde_json::to_string(&cfg).map_err(|e| CmdError::Internal(e.to_string()))?,
        enabled: true,
        created_at: now,
        updated_at: now,
    };
    let store = state.store.clone();
    blocking(move || store.write(move |c| repo::upsert_source(c, &rec))).await??;
    logs.clients.lock().await.remove(&name);
    Ok(SourceView::from(cfg))
}

#[tauri::command]
pub async fn cw_source_delete(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    name: String,
) -> Result<(), CmdError> {
    let store = state.store.clone();
    let n = name.clone();
    blocking(move || store.write(move |c| repo::delete_source(c, &n))).await??;
    logs.clients.lock().await.remove(&name);
    logs.session_keys.lock().await.remove(&name);
    strata_store::secrets::delete_aws(&name);
    Ok(())
}

pub fn mock_endpoint() -> Option<String> {
    strata_source_cloudwatch::config::mock_endpoint_from_env()
}

fn client_options() -> ClientOptions {
    strata_source_cloudwatch::config::options_from_env()
}

async fn client(state: &AppState, logs: &LogsState, name: &str) -> Result<Api, CmdError> {
    if let Some(a) = logs.clients.lock().await.get(name) {
        return Ok(a.clone());
    }
    let store = state.store.clone();
    let n = name.to_owned();
    let rec = blocking(move || store.read(|c| repo::get_source(c, &n)))
        .await??
        .ok_or_else(|| CmdError::NotFound(format!("no CloudWatch source named '{name}'")))?;
    let cfg = record_to_cfg(&rec)?;
    let keys = if cfg.credentials == CredentialMode::PastedKeys {
        match get_keys(logs, name).await {
            Some(k) => Some(k),
            None => {
                return Err(CmdError::Invalid(format!(
                    "no access keys for '{name}' (they were not remembered, or were removed). Use \"Update keys\" to paste them again."
                )));
            }
        }
    } else {
        None
    };
    let api = connect_with_keys(&cfg, &client_options(), keys.as_ref())
        .await
        .map_err(CmdError::Invalid)?;
    logs.clients
        .lock()
        .await
        .insert(name.to_owned(), api.clone());
    Ok(api)
}

#[tauri::command]
pub async fn cw_validate(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    source: String,
) -> Result<Validation, CmdError> {
    let api = client(&state, &logs, &source).await?;
    Ok(discover::validate(&api).await)
}

#[derive(Debug, Serialize)]
pub struct GroupsView {
    groups: Vec<LogGroupInfo>,
    truncated: bool,
}

#[tauri::command]
pub async fn cw_log_groups(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    source: String,
    pattern: Option<String>,
) -> Result<GroupsView, CmdError> {
    let api = client(&state, &logs, &source).await?;
    let (groups, truncated) = discover::list_log_groups(&api, pattern.as_deref(), 1000)
        .await
        .map_err(src_err)?;
    Ok(GroupsView { groups, truncated })
}

// ------------------------------------------------------------ queries

async fn store_result(logs: &LogsState, id: String, rs: ResultSet) -> Arc<RwLock<ResultSet>> {
    let arc = Arc::new(RwLock::new(rs));
    let mut q = logs.results.lock().await;
    q.retain(|(k, _)| k != &id);
    q.push_back((id, arc.clone()));
    while q.len() > MAX_RESULT_SETS {
        q.pop_front();
    }
    arc
}

async fn get_result(logs: &LogsState, id: &str) -> Result<Arc<RwLock<ResultSet>>, CmdError> {
    logs.results
        .lock()
        .await
        .iter()
        .find(|(k, _)| k == id)
        .map(|(_, v)| v.clone())
        .ok_or_else(|| CmdError::NotFound("this result was released; run the query again".into()))
}

fn read<T>(rs: &RwLock<ResultSet>, f: impl FnOnce(&ResultSet) -> T) -> Result<T, CmdError> {
    let g = rs
        .read()
        .map_err(|_| CmdError::Internal("result lock poisoned".into()))?;
    Ok(f(&g))
}

#[derive(Debug, Deserialize)]
pub struct QueryInput {
    query_id: String,
    source: String,
    groups: Vec<String>,
    start_ms: i64,
    end_ms: i64,
    pattern: Option<String>,
    min_level: Option<Level>,
    text: Option<String>,
    max_events: Option<usize>,
}

#[derive(Debug, Serialize)]
pub(crate) struct QueryView {
    result_id: String,
    completeness: Completeness,
    memory_capped: bool,
    stats: QueryStats,
    warnings: Vec<String>,
    total: usize,
    analysis: Analysis,
    page: Page,
}

#[derive(Debug, Clone, Serialize)]
struct Progress {
    query_id: String,
    events: usize,
}

#[tauri::command]
pub async fn cw_query(
    app: AppHandle,
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    input: QueryInput,
) -> Result<QueryView, CmdError> {
    if input.groups.is_empty() {
        return Err(CmdError::Invalid("select at least one log group".into()));
    }
    if input.groups.len() > 20 {
        return Err(CmdError::Invalid(
            "select at most 20 log groups per query".into(),
        ));
    }
    let max_events = input.max_events.unwrap_or(10_000).clamp(1, MAX_EVENTS);
    let api = client(&state, &logs, &input.source).await?;
    let source = CloudWatchSource::new(input.source.clone(), api);
    let token = CancellationToken::new();
    logs.cancels
        .lock()
        .await
        .insert(input.query_id.clone(), token.clone());

    let req = QueryRequest {
        streams: input.groups.clone(),
        range: TimeRange {
            start_ms: input.start_ms,
            end_ms: input.end_ms,
        },
        filter: CommonFilter {
            min_level: input.min_level,
            text: input.text.clone().filter(|t| !t.is_empty()),
            native_pattern: input.pattern.clone().filter(|p| !p.trim().is_empty()),
        },
        max_events,
        max_api_calls: 2_000,
        max_duration_ms: 120_000,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel::<strata_evidence_sources::EventBatch>(8);
    let consumer_token = token.clone();
    let qid = input.query_id.clone();
    let consumer = async move {
        let mut events = Vec::new();
        let mut bytes = 0usize;
        let mut capped = false;
        let mut last_emit = 0usize;
        while let Some(batch) = rx.recv().await {
            if capped {
                continue; // keep draining so producers stop cleanly
            }
            for e in batch {
                bytes += e.message.len();
                if bytes > MAX_MESSAGE_BYTES_TOTAL {
                    capped = true;
                    consumer_token.cancel();
                    break;
                }
                events.push(e);
            }
            if events.len() - last_emit >= 1000 {
                last_emit = events.len();
                let _ = app.emit(
                    "cw-progress",
                    Progress {
                        query_id: qid.clone(),
                        events: events.len(),
                    },
                );
            }
        }
        (events, capped)
    };
    let (outcome, (events, memory_capped)) =
        tokio::join!(source.query(req, tx, token.clone()), consumer);
    logs.cancels.lock().await.remove(&input.query_id);
    let outcome = outcome.map_err(src_err)?;
    let (start, end) = (input.start_ms, input.end_ms);
    let post = CommonFilter {
        min_level: input.min_level,
        text: input.text.clone().filter(|t| !t.is_empty()),
        native_pattern: None,
    };
    let rs =
        blocking(move || ResultSet::build_filtered(events, start, end, max_events, &post)).await?;
    let analysis = rs.analysis().clone();
    let total = rs.len();
    let page = rs.page(&PageFilter::default(), 0, FIRST_PAGE);
    store_result(&logs, input.query_id.clone(), rs).await;
    Ok(QueryView {
        result_id: input.query_id,
        completeness: outcome.completeness,
        memory_capped,
        stats: outcome.stats,
        warnings: outcome.warnings,
        total,
        analysis,
        page,
    })
}

/// Run any evidence source into a stored result set (shared by CloudWatch,
/// files, Loki and OTLP). Same bounds as `cw_query`: max events, 128 MB of
/// message text, cancellable through `cw_cancel(query_id)`.
pub(crate) async fn run_and_store(
    app: &AppHandle,
    logs: &LogsState,
    source: &dyn EvidenceSource,
    query_id: String,
    req: QueryRequest,
) -> Result<QueryView, CmdError> {
    let token = CancellationToken::new();
    logs.cancels
        .lock()
        .await
        .insert(query_id.clone(), token.clone());
    let (start, end, max_events) = (req.range.start_ms, req.range.end_ms, req.max_events);
    let post = CommonFilter {
        min_level: req.filter.min_level,
        text: req.filter.text.clone(),
        native_pattern: None,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel::<strata_evidence_sources::EventBatch>(8);
    let consumer_token = token.clone();
    let qid = query_id.clone();
    let app2 = app.clone();
    let consumer = async move {
        let mut events = Vec::new();
        let mut bytes = 0usize;
        let mut capped = false;
        let mut last_emit = 0usize;
        while let Some(batch) = rx.recv().await {
            if capped {
                continue;
            }
            for e in batch {
                bytes += e.message.len();
                if bytes > MAX_MESSAGE_BYTES_TOTAL {
                    capped = true;
                    consumer_token.cancel();
                    break;
                }
                events.push(e);
            }
            if events.len() - last_emit >= 1000 {
                last_emit = events.len();
                let _ = app2.emit(
                    "cw-progress",
                    Progress {
                        query_id: qid.clone(),
                        events: events.len(),
                    },
                );
            }
        }
        (events, capped)
    };
    let (outcome, (events, memory_capped)) =
        tokio::join!(source.query(req, tx, token.clone()), consumer);
    logs.cancels.lock().await.remove(&query_id);
    let outcome = outcome.map_err(src_err)?;
    let rs =
        blocking(move || ResultSet::build_filtered(events, start, end, max_events, &post)).await?;
    let analysis = rs.analysis().clone();
    let total = rs.len();
    let page = rs.page(&PageFilter::default(), 0, FIRST_PAGE);
    store_result(logs, query_id.clone(), rs).await;
    Ok(QueryView {
        result_id: query_id,
        completeness: outcome.completeness,
        memory_capped,
        stats: outcome.stats,
        warnings: outcome.warnings,
        total,
        analysis,
        page,
    })
}

/// A stored result set by id.
pub(crate) async fn result_set(logs: &LogsState, id: &str) -> Option<Arc<RwLock<ResultSet>>> {
    logs.results
        .lock()
        .await
        .iter()
        .find(|(k, _)| k == id)
        .map(|(_, v)| v.clone())
}

/// Every stored result set (newest last).
pub(crate) async fn all_result_sets(logs: &LogsState) -> Vec<(String, Arc<RwLock<ResultSet>>)> {
    logs.results.lock().await.iter().cloned().collect()
}

#[tauri::command]
pub async fn cw_cancel(logs: State<'_, LogsState>, query_id: String) -> Result<(), CmdError> {
    if let Some(t) = logs.cancels.lock().await.get(&query_id) {
        t.cancel();
    }
    Ok(())
}

#[tauri::command]
pub async fn cw_page(
    logs: State<'_, LogsState>,
    result_id: String,
    filter: PageFilter,
    offset: usize,
    limit: usize,
) -> Result<Page, CmdError> {
    let rs = get_result(&logs, &result_id).await?;
    blocking(move || read(&rs, |r| r.page(&filter, offset, limit))).await?
}

#[tauri::command]
pub async fn cw_event(
    logs: State<'_, LogsState>,
    result_id: String,
    idx: usize,
    reveal: bool,
) -> Result<EventDetail, CmdError> {
    let rs = get_result(&logs, &result_id).await?;
    read(&rs, |r| r.detail(idx, reveal))?
        .ok_or_else(|| CmdError::NotFound("event not found".into()))
}

#[tauri::command]
pub async fn cw_release(logs: State<'_, LogsState>, result_id: String) -> Result<(), CmdError> {
    logs.results.lock().await.retain(|(k, _)| k != &result_id);
    Ok(())
}

// ------------------------------------------------------------ Logs Insights

#[tauri::command]
pub fn cw_insights_estimate(
    groups: Vec<LogGroupInfo>,
    start_ms: i64,
    end_ms: i64,
    usd_per_gb: Option<f64>,
) -> CostEstimate {
    let pricing = InsightsPricing {
        usd_per_gb: usd_per_gb
            .filter(|p| *p > 0.0 && *p < 10.0)
            .unwrap_or(0.005),
        ..Default::default()
    };
    estimate_insights_cost(&groups, TimeRange { start_ms, end_ms }, now_ms(), pricing)
}

#[derive(Debug, Serialize)]
pub struct InsightsTemplate {
    name: &'static str,
    query: &'static str,
}

#[tauri::command]
pub fn cw_insights_templates() -> Vec<InsightsTemplate> {
    insights::TEMPLATES
        .iter()
        .map(|(name, query)| InsightsTemplate { name, query })
        .collect()
}

#[derive(Debug, Deserialize)]
pub struct InsightsInput {
    query_id: String,
    source: String,
    groups: Vec<String>,
    start_ms: i64,
    end_ms: i64,
    query: String,
    limit: Option<i32>,
    usd_per_gb: Option<f64>,
}

#[tauri::command]
pub async fn cw_insights_run(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    input: InsightsInput,
) -> Result<InsightsResult, CmdError> {
    let api = client(&state, &logs, &input.source).await?;
    let token = CancellationToken::new();
    logs.cancels
        .lock()
        .await
        .insert(input.query_id.clone(), token.clone());
    let req = insights::InsightsRequest {
        groups: input.groups.clone(),
        range: TimeRange {
            start_ms: input.start_ms,
            end_ms: input.end_ms,
        },
        query: input.query.clone(),
        limit: input.limit.unwrap_or(1000).clamp(1, 10_000),
        usd_per_gb: input
            .usd_per_gb
            .filter(|p| *p > 0.0 && *p < 10.0)
            .unwrap_or(0.005),
        poll_interval: Duration::from_millis(800),
        max_wait: Duration::from_secs(300),
    };
    let r = insights::run(&api, &req, token).await;
    logs.cancels.lock().await.remove(&input.query_id);
    let mut r = r.map_err(src_err)?;
    for row in &mut r.rows {
        for v in row.values_mut() {
            *v = redact(v).into_owned();
        }
    }
    Ok(r)
}

// ------------------------------------------------------------ follow

#[derive(Debug, Deserialize)]
pub struct FollowInput {
    follow_id: String,
    source: String,
    groups: Vec<String>,
    pattern: Option<String>,
    lookback_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct FollowView {
    result_id: String,
    new_events: usize,
    total: usize,
    possible_gaps: Vec<String>,
    high_water_ms: i64,
    analysis: Analysis,
    page: Page,
}

#[tauri::command]
pub async fn cw_follow_start(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    input: FollowInput,
) -> Result<(), CmdError> {
    if input.groups.is_empty() || input.groups.len() > 10 {
        return Err(CmdError::Invalid("follow 1–10 log groups".into()));
    }
    let api = client(&state, &logs, &input.source).await?;
    let now = now_ms();
    let lookback = input
        .lookback_ms
        .unwrap_or(5 * 60_000)
        .clamp(10_000, 3_600_000);
    let follower = Follower::new(
        &input.source,
        input.groups,
        input.pattern.filter(|p| !p.trim().is_empty()),
        now - lookback,
        strata_source_cloudwatch::follow::DEFAULT_OVERLAP_MS,
    );
    store_result(
        &logs,
        input.follow_id.clone(),
        ResultSet::build(vec![], now - lookback, now, FOLLOW_MAX_EVENTS),
    )
    .await;
    logs.follows
        .lock()
        .await
        .insert(input.follow_id, (follower, api));
    Ok(())
}

#[tauri::command]
pub async fn cw_follow_poll(
    logs: State<'_, LogsState>,
    follow_id: String,
) -> Result<FollowView, CmdError> {
    let (mut follower, api) = logs
        .follows
        .lock()
        .await
        .remove(&follow_id)
        .ok_or_else(|| CmdError::NotFound("follow session is stopped".into()))?;
    let now = now_ms();
    let polled = follower.poll(&api, now).await;
    let high_water = follower.high_water_ms();
    logs.follows
        .lock()
        .await
        .insert(follow_id.clone(), (follower, api));
    let batch = polled.map_err(src_err)?;
    let new_events = batch.events.len();
    let rs = get_result(&logs, &follow_id).await?;
    let view = blocking(move || -> Result<(Analysis, Page, usize), CmdError> {
        let mut g = rs
            .write()
            .map_err(|_| CmdError::Internal("result lock poisoned".into()))?;
        let old = std::mem::replace(&mut *g, ResultSet::build(vec![], 0, 1, 1));
        *g = old.extend(batch.events, now, FOLLOW_MAX_EVENTS);
        Ok((
            g.analysis().clone(),
            g.page(&PageFilter::default(), 0, FIRST_PAGE),
            g.len(),
        ))
    })
    .await??;
    Ok(FollowView {
        result_id: follow_id,
        new_events,
        total: view.2,
        possible_gaps: batch.possible_gaps,
        high_water_ms: high_water,
        analysis: view.0,
        page: view.1,
    })
}

#[tauri::command]
pub async fn cw_follow_stop(logs: State<'_, LogsState>, follow_id: String) -> Result<(), CmdError> {
    logs.follows.lock().await.remove(&follow_id);
    Ok(())
}
