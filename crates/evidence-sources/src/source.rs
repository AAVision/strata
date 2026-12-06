//! The `EvidenceSource` trait and its request/outcome types (docs/evidence-sources.md §2).
//! Object-safe (boxed futures) so sources can be configured at runtime.

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{EvidenceEvent, Level};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    /// Unix ms, inclusive.
    pub start_ms: i64,
    /// Unix ms, exclusive.
    pub end_ms: i64,
}

impl TimeRange {
    pub fn duration_ms(&self) -> i64 {
        (self.end_ms - self.start_ms).max(0)
    }
}

/// What a source can do. The UI and engine never assume a feature a source lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub historical_query: bool,
    pub live_tail: bool,
    pub full_text_search: bool,
    pub native_query: bool,
    pub supports_pagination: bool,
    pub supports_time_range: bool,
    pub rate_limited: bool,
}

/// The simple filter every adapter translates. Whatever a backend cannot
/// express is applied locally after fetching, and reported as such.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommonFilter {
    pub min_level: Option<Level>,
    pub text: Option<String>,
    /// Native filter syntax passed through as-is (e.g. a CloudWatch filter pattern).
    pub native_pattern: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryRequest {
    pub streams: Vec<String>,
    pub range: TimeRange,
    pub filter: CommonFilter,
    pub max_events: usize,
    pub max_api_calls: u32,
    pub max_duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostKind {
    /// Computed from billing facts.
    Exact,
    /// Rough, with assumptions stated in `note`.
    Rough,
    /// No per-volume charge known for this operation.
    NoScanCharge,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostEstimate {
    pub kind: CostKind,
    pub bytes: Option<u64>,
    pub usd_low: Option<f64>,
    pub usd_high: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryStats {
    pub api_calls: u32,
    pub pages: u32,
    pub events_received: u64,
    pub events_after_local_filter: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    /// A limit stopped the query before the range was exhausted.
    Truncated {
        limit: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryOutcome {
    pub completeness: Completeness,
    pub stats: QueryStats,
    pub warnings: Vec<String>,
}

/// A batch of events sent to the consumer. Batches are bounded (≤ 1000 events).
pub type EventBatch = Vec<EvidenceEvent>;
/// Bounded channel: a slow consumer slows the source down (backpressure).
pub type EventSink = mpsc::Sender<EventBatch>;

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("credentials: {0}")]
    Credentials(String),
    #[error("access denied: {0}")]
    AccessDenied(String),
    #[error("throttled by the service after retries: {0}")]
    Throttled(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("service error: {0}")]
    Service(String),
    #[error("the consumer stopped receiving events")]
    SinkClosed,
}

pub trait EvidenceSource: Send + Sync {
    fn source_id(&self) -> &str;
    fn capabilities(&self) -> Capabilities;
    /// Never reads data; returns how expensive a query would be, if knowable.
    fn estimate_cost<'a>(
        &'a self,
        req: &'a QueryRequest,
    ) -> BoxFuture<'a, Result<CostEstimate, SourceError>>;
    /// Stream matching events into `sink`. Returns when done, cancelled, or a limit is hit.
    fn query<'a>(
        &'a self,
        req: QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<QueryOutcome, SourceError>>;
}

/// Source-side (pre-join) filter: drops only events with a KNOWN level below the
/// minimum. Events without a level are kept because they may be continuation
/// lines of a multi-line record (stack-trace frames); [`post_join_match`] applies
/// the strict filter after joining.
pub fn local_match(f: &CommonFilter, ev: &EvidenceEvent) -> bool {
    if let (Some(min), Some(l)) = (f.min_level, ev.level) {
        if l < min {
            return false;
        }
    }
    true
}

/// Strict filter, applied after multi-line joining.
pub fn post_join_match(f: &CommonFilter, ev: &EvidenceEvent) -> bool {
    if let Some(min) = f.min_level {
        match ev.level {
            Some(l) if l >= min => {}
            _ => return false,
        }
    }
    if let Some(t) = f.text.as_deref().filter(|t| !t.is_empty()) {
        if !ev.message.to_lowercase().contains(&t.to_lowercase()) {
            return false;
        }
    }
    true
}
