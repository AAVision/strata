//! Shared contract suite (`evidence-sources.md` §3). Every adapter runs it
//! against its mock or fixture backend:
//!
//! - same event set with a capacity-1 sink and a slow consumer (backpressure, no loss);
//! - `max_events` respected, truncation reported when it bites;
//! - cancellation returns promptly (< 1 s) as `Cancelled` or finishes;
//! - events ordered by timestamp within a stream, unless the adapter says otherwise;
//! - `estimate_cost` answers without reading data (the factory's counter must not move);
//! - every event is bounded (message ≤ MAX_MESSAGE_BYTES, ids ≤ MAX_IDS).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    Completeness, EvidenceEvent, EvidenceSource, MAX_MESSAGE_BYTES, QueryOutcome, QueryRequest,
};

#[derive(Debug, Clone, Default)]
pub struct ContractReport {
    pub events: usize,
    pub checks: Vec<String>,
}

/// Counts data-reading operations of a source under test (the adapter's mock
/// or reader increments it), so `estimate_cost` can be shown not to read data.
#[derive(Debug, Clone, Default)]
pub struct ReadCounter(pub Arc<AtomicU64>);

impl ReadCounter {
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

async fn collect(
    src: &dyn EvidenceSource,
    req: QueryRequest,
    cap: usize,
    slow: bool,
    cancel: CancellationToken,
) -> Result<(Vec<EvidenceEvent>, QueryOutcome), String> {
    let (tx, mut rx) = mpsc::channel(cap);
    let consumer = tokio::spawn(async move {
        let mut out = Vec::new();
        while let Some(batch) = rx.recv().await {
            out.extend(batch);
            if slow {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        out
    });
    let outcome = src
        .query(req, tx, cancel)
        .await
        .map_err(|e| e.to_string())?;
    let events = consumer.await.map_err(|e| e.to_string())?;
    Ok((events, outcome))
}

fn ids(ev: &[EvidenceEvent]) -> BTreeSet<String> {
    ev.iter().map(|e| e.event_id.clone()).collect()
}

/// Run every check. `ordered`: the adapter promises timestamp order within a stream.
pub async fn run_all(
    src: &dyn EvidenceSource,
    req: QueryRequest,
    reads: &ReadCounter,
    ordered: bool,
) -> Result<ContractReport, String> {
    let mut r = ContractReport::default();

    // estimate_cost reads nothing.
    let before = reads.get();
    src.estimate_cost(&req).await.map_err(|e| e.to_string())?;
    if reads.get() != before {
        return Err("estimate_cost performed data reads".into());
    }
    r.checks.push("estimate_cost made no data reads".into());

    // Baseline.
    let (base, outcome) = collect(src, req.clone(), 64, false, CancellationToken::new()).await?;
    r.events = base.len();
    if base.len() > req.max_events {
        return Err(format!(
            "emitted {} events with max_events {}",
            base.len(),
            req.max_events
        ));
    }
    for e in &base {
        if e.message.len() > MAX_MESSAGE_BYTES || e.ids.len() > crate::ids::MAX_IDS {
            return Err(format!("event {} is not bounded", e.event_id));
        }
    }
    if ids(&base).len() != base.len() {
        return Err("duplicate event ids in one query".into());
    }
    r.checks.push(format!(
        "baseline: {} events, {:?}",
        base.len(),
        outcome.completeness
    ));

    if ordered {
        let mut last: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
        for e in &base {
            if let Some(prev) = last.insert(e.stream.as_str(), e.timestamp_ms)
                && e.timestamp_ms < prev
            {
                return Err(format!(
                    "stream {} out of order at {}",
                    e.stream, e.event_id
                ));
            }
        }
        r.checks
            .push("ordered by timestamp within each stream".into());
    }

    // Backpressure: capacity 1, slow consumer, identical set.
    let (slow, _) = collect(src, req.clone(), 1, true, CancellationToken::new()).await?;
    if ids(&slow) != ids(&base) {
        return Err(format!(
            "capacity-1 run differs: {} vs {} events",
            slow.len(),
            base.len()
        ));
    }
    r.checks
        .push("capacity-1 sink with slow consumer: same events".into());

    // Limit.
    if base.len() >= 2 {
        let n = base.len() / 2;
        let mut lr = req.clone();
        lr.max_events = n;
        let (lim, lo) = collect(src, lr, 64, false, CancellationToken::new()).await?;
        if lim.len() > n {
            return Err(format!("max_events {n} exceeded: {}", lim.len()));
        }
        if !matches!(lo.completeness, Completeness::Truncated { .. }) {
            return Err(format!(
                "max_events {n} bit but completeness is {:?}",
                lo.completeness
            ));
        }
        r.checks.push(format!(
            "max_events {n}: {} events, truncation reported",
            lim.len()
        ));
    }

    // Cancellation.
    let cancel = CancellationToken::new();
    cancel.cancel();
    let t0 = Instant::now();
    let (_, co) = collect(src, req.clone(), 1, true, cancel).await?;
    if t0.elapsed() > Duration::from_secs(1) {
        return Err(format!("cancel took {:?}", t0.elapsed()));
    }
    if !matches!(
        co.completeness,
        Completeness::Cancelled | Completeness::Complete
    ) {
        return Err(format!("cancelled query reported {:?}", co.completeness));
    }
    r.checks.push(format!(
        "pre-cancelled query returned in {:?} ({:?})",
        t0.elapsed(),
        co.completeness
    ));
    Ok(r)
}
