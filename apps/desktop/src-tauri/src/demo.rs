//! Synthetic demo workspace: everything generated in memory by the fixture
//! generator, no database and no network. Lets every screen (schema map, Dig
//! Site, logs, correlation) be tried and tested without real data. Every
//! response is labelled synthetic.

use std::collections::{BTreeSet, HashMap};

use futures::future::BoxFuture;
use strata_correlate::{EntityMap, RowLookup, correlate, propose};
use strata_evidence_sources::{CommonFilter, IdKind, QueryRequest, TimeRange};
use strata_fixtures::generate::{Counts, Size, customer_created_at, order_facts};
use strata_profiler::CatalogSnapshot;
use tauri::{AppHandle, State};

use crate::error::CmdError;
use crate::evidence::CorrelationView;
use crate::logs::{LogsState, QueryView, result_set, run_and_store};

const SEED: u64 = 42;

#[tauri::command]
pub fn demo_schema() -> CatalogSnapshot {
    strata_eras::fixture::catalog_snapshot(Size::Xs)
}

/// Generate synthetic application logs (20,000 lines referencing fixture rows)
/// into a temp file and load them through the file adapter.
#[tauri::command]
pub async fn demo_logs(
    app: AppHandle,
    logs: State<'_, LogsState>,
    query_id: String,
) -> Result<QueryView, CmdError> {
    let (text, _) = strata_fixtures::logs::generate(SEED, Size::Xs, 20_000);
    let dir = std::env::temp_dir().join("strata-demo");
    std::fs::create_dir_all(&dir).map_err(|e| CmdError::Internal(e.to_string()))?;
    let path = dir.join("app.log");
    std::fs::write(&path, text).map_err(|e| CmdError::Internal(e.to_string()))?;
    let src = strata_source_files::FileSource::new("synthetic app.log", vec![path])
        .map_err(|e| CmdError::Invalid(e.to_string()))?;
    let req = QueryRequest {
        streams: vec![],
        range: TimeRange {
            start_ms: 0,
            end_ms: i64::MAX / 4,
        },
        filter: CommonFilter::default(),
        max_events: 50_000,
        max_api_calls: 0,
        max_duration_ms: 120_000,
    };
    run_and_store(&app, &logs, &src, query_id, req).await
}

struct FixtureRows {
    counts: Counts,
}

impl RowLookup for FixtureRows {
    fn lookup<'a>(
        &'a mut self,
        map: &'a EntityMap,
        keys: &'a [String],
    ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>> {
        Box::pin(async move {
            let mut out = HashMap::new();
            for k in keys {
                let Ok(id) = k.parse::<u64>() else { continue };
                let created = match map.table.as_str() {
                    "shop.orders" if (1..=self.counts.orders).contains(&id) => {
                        Some(order_facts(SEED, &self.counts, id).created_at)
                    }
                    "shop.customers" if (1..=self.counts.customers).contains(&id) => {
                        Some(customer_created_at(SEED, &self.counts, id))
                    }
                    _ => None,
                };
                if let Some(s) = created {
                    out.insert(k.clone(), Some(s * 1_000_000));
                }
            }
            Ok(out)
        })
    }
}

/// Correlate a result set with the synthetic fixture rows (in memory).
#[tauri::command]
pub async fn demo_correlate(
    logs: State<'_, LogsState>,
    result_id: String,
) -> Result<CorrelationView, CmdError> {
    let rs = result_set(&logs, &result_id)
        .await
        .ok_or_else(|| CmdError::NotFound("result set expired".into()))?;
    let events = rs
        .read()
        .map_err(|_| CmdError::Internal("lock".into()))?
        .events()
        .to_vec();
    let snap = demo_schema();
    let entities: BTreeSet<String> = events
        .iter()
        .flat_map(|e| &e.ids)
        .filter_map(|i| match &i.kind {
            IdKind::Entity(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let maps = propose(&snap, &entities);
    let mut rows = FixtureRows {
        counts: Counts::for_size(Size::Xs),
    };
    let rep = correlate(&events, maps, &mut rows)
        .await
        .map_err(CmdError::Invalid)?;
    Ok(rep.into())
}
