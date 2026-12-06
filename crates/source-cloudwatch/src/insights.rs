//! Logs Insights: start, poll, collect, stop on cancel. Results are bounded by
//! the `limit` given to StartQuery (max 10,000 rows, an AWS limit).

use std::collections::BTreeMap;
use std::time::Duration;

use aws_sdk_cloudwatchlogs::types::QueryStatus;
use serde::Serialize;
use stratadb_evidence_sources::{SourceError, TimeRange};
use tokio_util::sync::CancellationToken;

use crate::api::Api;

/// AWS allows up to 50 log groups per Insights query.
pub const MAX_INSIGHTS_GROUPS: usize = 50;

#[derive(Debug, Clone, Default, Serialize)]
pub struct InsightsStats {
    pub records_matched: f64,
    pub records_scanned: f64,
    pub bytes_scanned: f64,
    /// Cost of this query at the given price (from actual bytes scanned).
    pub usd_actual: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct InsightsResult {
    pub query_id: String,
    pub status: String,
    pub columns: Vec<String>,
    pub rows: Vec<BTreeMap<String, String>>,
    pub stats: InsightsStats,
}

/// Parameters of one Logs Insights run.
#[derive(Debug, Clone)]
pub struct InsightsRequest {
    pub groups: Vec<String>,
    pub range: TimeRange,
    pub query: String,
    pub limit: i32,
    pub usd_per_gb: f64,
    pub poll_interval: Duration,
    pub max_wait: Duration,
}

pub async fn run(
    api: &Api,
    req: &InsightsRequest,
    cancel: CancellationToken,
) -> Result<InsightsResult, SourceError> {
    let InsightsRequest {
        groups,
        range,
        query,
        limit,
        usd_per_gb,
        poll_interval,
        max_wait,
    } = req;
    let (range, limit, usd_per_gb, poll_interval, max_wait) =
        (*range, *limit, *usd_per_gb, *poll_interval, *max_wait);
    if groups.is_empty() || groups.len() > MAX_INSIGHTS_GROUPS {
        return Err(SourceError::Invalid(format!(
            "select 1–{MAX_INSIGHTS_GROUPS} log groups for Logs Insights"
        )));
    }
    if query.trim().is_empty() {
        return Err(SourceError::Invalid("query is empty".into()));
    }
    let id = api
        .start_query(
            groups,
            range.start_ms / 1000,
            (range.end_ms + 999) / 1000,
            query,
            limit,
        )
        .await?;
    let started = tokio::time::Instant::now();
    loop {
        let out = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = api.stop_query(&id).await;
                return Err(SourceError::Invalid("cancelled".into()));
            }
            r = api.get_query_results(&id) => r?,
        };
        match out.status() {
            Some(QueryStatus::Running | QueryStatus::Scheduled) => {
                if started.elapsed() > max_wait {
                    let _ = api.stop_query(&id).await;
                    return Err(SourceError::Invalid(format!(
                        "query still running after {}s; stopped it",
                        max_wait.as_secs()
                    )));
                }
                tokio::time::sleep(poll_interval).await;
                continue;
            }
            other => {
                let other = other
                    .map(|s| s.as_str().to_owned())
                    .unwrap_or_else(|| "Unknown".into());
                let mut columns: Vec<String> = Vec::new();
                let rows: Vec<BTreeMap<String, String>> = out
                    .results()
                    .iter()
                    .map(|row| {
                        let mut m = BTreeMap::new();
                        for f in row {
                            let (Some(k), Some(v)) = (f.field(), f.value()) else {
                                continue;
                            };
                            if k == "@ptr" {
                                continue; // internal pointer, not useful to show
                            }
                            if !columns.iter().any(|c| c == k) {
                                columns.push(k.to_owned());
                            }
                            m.insert(k.to_owned(), v.to_owned());
                        }
                        m
                    })
                    .collect();
                let stats = out
                    .statistics()
                    .map(|s| InsightsStats {
                        records_matched: s.records_matched(),
                        records_scanned: s.records_scanned(),
                        bytes_scanned: s.bytes_scanned(),
                        usd_actual: s.bytes_scanned() / 1e9 * usd_per_gb,
                    })
                    .unwrap_or_default();
                return Ok(InsightsResult {
                    query_id: id,
                    status: other,
                    columns,
                    rows,
                    stats,
                });
            }
        }
    }
}

/// Ready-made queries offered in the UI. Plain Logs Insights syntax.
pub const TEMPLATES: &[(&str, &str)] = &[
    (
        "Latest errors",
        "fields @timestamp, @logStream, @message\n| filter @message like /(?i)(error|exception|traceback)/\n| sort @timestamp desc\n| limit 200",
    ),
    (
        "Error count per 5 minutes",
        "filter @message like /(?i)(error|exception)/\n| stats count(*) as errors by bin(5m)",
    ),
    (
        "Top error messages",
        "filter @message like /(?i)error/\n| stats count(*) as n by @message\n| sort n desc\n| limit 50",
    ),
    (
        "Lambda: slowest invocations",
        "filter @type = \"REPORT\"\n| fields @requestId, @duration, @maxMemoryUsed\n| sort @duration desc\n| limit 50",
    ),
    (
        "Events for one request id",
        "fields @timestamp, @logStream, @message\n| filter @message like /REQUEST_ID/\n| sort @timestamp asc",
    ),
];
