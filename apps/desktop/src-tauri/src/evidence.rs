//! Evidence beyond CloudWatch: log files, Grafana Loki and OTLP/JSON files,
//! queried into the same result sets the Logs viewer pages through, plus
//! correlation of a result set with an open database session.

use std::collections::BTreeSet;
use std::path::PathBuf;

use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use strata_correlate::{CorrelationReport, Link, correlate, pg::PgLookup, propose};
use strata_evidence_sources::redact::redact;
use strata_evidence_sources::{
    CommonFilter, EvidenceSource, IdKind, Level, QueryRequest, TimeRange,
};
use strata_profiler::DiscoverOptions;
use strata_seance::Mention;
use tauri::{AppHandle, State};

use crate::error::CmdError;
use crate::logs::{LogsState, MAX_EVENTS, QueryView, all_result_sets, result_set, run_and_store};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvSource {
    Files {
        paths: Vec<String>,
    },
    Otlp {
        paths: Vec<String>,
    },
    Loki {
        url: String,
        selector: String,
        #[serde(default)]
        tenant: Option<String>,
        /// Bearer token (Grafana service account). Memory only, for this query.
        #[serde(default)]
        token: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
pub struct EvQueryInput {
    query_id: String,
    source: EvSource,
    start_ms: i64,
    end_ms: i64,
    #[serde(default)]
    min_level: Option<Level>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    max_events: Option<usize>,
}

fn paths(v: &[String]) -> Result<Vec<PathBuf>, CmdError> {
    let out: Vec<PathBuf> = v
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    if out.is_empty() {
        return Err(CmdError::Invalid(
            "give at least one file or folder path".into(),
        ));
    }
    if out.len() > 200 {
        return Err(CmdError::Invalid("at most 200 paths".into()));
    }
    Ok(out)
}

#[tauri::command]
pub async fn ev_query(
    app: AppHandle,
    logs: State<'_, LogsState>,
    input: EvQueryInput,
) -> Result<QueryView, CmdError> {
    let max_events = input.max_events.unwrap_or(10_000).clamp(1, MAX_EVENTS);
    let filter = CommonFilter {
        min_level: input.min_level,
        text: input.text.clone().filter(|t| !t.is_empty()),
        native_pattern: None,
    };
    let mut req = QueryRequest {
        streams: vec![],
        range: TimeRange {
            start_ms: input.start_ms,
            end_ms: input.end_ms,
        },
        filter,
        max_events,
        max_api_calls: 2_000,
        max_duration_ms: 120_000,
    };
    let source: Box<dyn EvidenceSource> = match input.source {
        EvSource::Files { paths: p } => Box::new(
            strata_source_files::FileSource::new("files", paths(&p)?)
                .map_err(|e| CmdError::Invalid(e.to_string()))?,
        ),
        EvSource::Otlp { paths: p } => Box::new(
            strata_source_otel::OtlpFileSource::new("otlp", paths(&p)?)
                .map_err(|e| CmdError::Invalid(e.to_string()))?,
        ),
        EvSource::Loki {
            url,
            selector,
            tenant,
            token,
        } => {
            req.streams = vec![selector];
            let auth = match token.filter(|t| !t.is_empty()) {
                Some(t) => strata_source_loki::Auth::Bearer(SecretString::from(t)),
                None => strata_source_loki::Auth::None,
            };
            Box::new(
                strata_source_loki::LokiSource::new(
                    strata_source_loki::LokiConfig {
                        name: "loki".into(),
                        base_url: url,
                        tenant: tenant.filter(|t| !t.is_empty()),
                        page_size: 1000,
                    },
                    auth,
                )
                .map_err(|e| CmdError::Invalid(e.to_string()))?,
            )
        }
    };
    run_and_store(&app, &logs, source.as_ref(), input.query_id, req).await
}

#[derive(Debug, Serialize)]
pub(crate) struct CorrelationView {
    mappings: Vec<strata_correlate::EntityMap>,
    links_total: usize,
    links_existing: usize,
    links_missing: usize,
    weak: usize,
    before_row: usize,
    unmapped: std::collections::BTreeMap<String, u64>,
    type_mismatch: u64,
    /// Lookups that failed, e.g. `app.people.id: permission denied`.
    errors: Vec<String>,
    lookups: u32,
    truncated: bool,
    /// First 300 links, missing rows first.
    sample: Vec<Link>,
    claims: Vec<strata_core::Claim>,
}

impl From<CorrelationReport> for CorrelationView {
    fn from(r: CorrelationReport) -> Self {
        let mut sample: Vec<Link> = r
            .links
            .iter()
            .filter(|l| !l.exists)
            .take(150)
            .cloned()
            .collect();
        sample.extend(
            r.links
                .iter()
                .filter(|l| l.exists)
                .take(300 - sample.len())
                .cloned(),
        );
        Self {
            links_total: r.links.len(),
            links_existing: r.links.iter().filter(|l| l.exists).count(),
            links_missing: r.links.iter().filter(|l| !l.exists).count(),
            weak: r.links.iter().filter(|l| l.weak).count(),
            before_row: r.links.iter().filter(|l| l.before_row).count(),
            mappings: r.mappings,
            unmapped: r.unmapped,
            type_mismatch: r.type_mismatch,
            errors: r.errors,
            lookups: r.lookups,
            truncated: r.truncated,
            sample,
            claims: r.claims,
        }
    }
}

/// Link a stored result set's entity ids to rows of an open database session.
#[tauri::command]
pub async fn ev_correlate(
    state: State<'_, AppState>,
    logs: State<'_, LogsState>,
    result_id: String,
    session_id: String,
) -> Result<CorrelationView, CmdError> {
    let s = state
        .sessions
        .lock()
        .await
        .get(&session_id)
        .cloned()
        .ok_or_else(|| CmdError::NotFound("database session closed".into()))?;
    let rs = result_set(&logs, &result_id)
        .await
        .ok_or_else(|| CmdError::NotFound("result set expired; run the query again".into()))?;
    let events = rs
        .read()
        .map_err(|_| CmdError::Internal("result set lock poisoned".into()))?
        .events()
        .to_vec();
    let snap = strata_profiler::discover(&s.pool, DiscoverOptions::default()).await?;
    let entities: BTreeSet<String> = events
        .iter()
        .flat_map(|e| &e.ids)
        .filter_map(|i| match &i.kind {
            IdKind::Entity(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let maps = propose(&snap, &entities);
    let mut lookup = PgLookup {
        pool: &s.pool,
        snap: &snap,
    };
    let rep = correlate(&events, maps, &mut lookup)
        .await
        .map_err(CmdError::Invalid)?;
    Ok(rep.into())
}

/// Evidence records in open result sets that mention row `key` of `table`:
/// an entity id that maps to this table (same rules as "Database links",
/// including foreign-key names such as `buyer_id → accounts`) with that
/// value, or, for long keys such as UUIDs, the key anywhere in the text.
pub(crate) async fn mentions(
    logs: &LogsState,
    snap: &strata_profiler::schema::CatalogSnapshot,
    table: &str,
    key: &str,
) -> Vec<Mention> {
    use strata_correlate::{KeyType, normalize_key};
    let names = strata_correlate::entities_for_table(snap, table);
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    let key_int = digits.then(|| normalize_key(KeyType::Integer, key));
    let key_lc = key.to_ascii_lowercase();
    // Text search only for keys too specific to collide (UUIDs, long codes).
    let text_search = !digits && key.len() >= 8;
    let mut out = Vec::new();
    for (_, rs) in all_result_sets(logs).await {
        let Ok(rs) = rs.read() else { continue };
        for e in rs.events() {
            let by_id = e.ids.iter().find(|id| {
                let IdKind::Entity(n) = &id.kind else {
                    return false;
                };
                names.contains(n)
                    && match &key_int {
                        Some(k) => {
                            id.value.bytes().all(|b| b.is_ascii_digit())
                                && &normalize_key(KeyType::Integer, &id.value) == k
                        }
                        None => id.value.eq_ignore_ascii_case(key),
                    }
            });
            let via = match by_id {
                Some(id) => id.source.clone(),
                None if text_search
                    && (e.message.to_ascii_lowercase().contains(&key_lc)
                        || e.fields.as_ref().is_some_and(|f| {
                            f.to_string().to_ascii_lowercase().contains(&key_lc)
                        })) =>
                {
                    "key in text".to_owned()
                }
                None => continue,
            };
            out.push(Mention {
                source_id: e.source_id.clone(),
                event_id: e.event_id.clone(),
                ts_ms: e.timestamp_ms,
                level: e.level.map(|l| format!("{l:?}").to_uppercase()),
                preview: redact(e.message.lines().next().unwrap_or(""))
                    .chars()
                    .take(160)
                    .collect(),
                via,
                weak_id: key_int.as_deref().is_some_and(|k| k.len() < 6),
            });
            if out.len() >= 500 {
                break;
            }
        }
    }
    out.sort_by_key(|m| m.ts_ms);
    out
}
