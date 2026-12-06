//! Historical queries with FilterLogEvents, implementing `EvidenceSource`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use aws_sdk_cloudwatchlogs::types::FilteredLogEvent;
use futures::future::BoxFuture;
use futures::stream::{self, StreamExt};
use stratadb_evidence_sources::source::local_match;
use stratadb_evidence_sources::{
    Capabilities, Completeness, CostEstimate, EventSink, EvidenceEvent, EvidenceSource,
    MAX_MESSAGE_BYTES, QueryOutcome, QueryRequest, QueryStats, RawRef, SourceError, TsProvenance,
    ids, parse,
};
use tokio_util::sync::CancellationToken;

use crate::api::Api;
use crate::cost::filter_events_cost_note;

/// Log groups queried concurrently (bounded so the account's rate limit is respected).
pub const GROUP_CONCURRENCY: usize = 3;
/// Events per page requested from AWS.
pub const PAGE_LIMIT: i32 = 1000;
/// Events per batch sent to the consumer.
pub const BATCH: usize = 500;

#[derive(Debug, Clone)]
pub struct CloudWatchSource {
    id: String,
    api: Api,
}

impl CloudWatchSource {
    pub fn new(id: impl Into<String>, api: Api) -> Self {
        Self { id: id.into(), api }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }
}

fn truncate_utf8(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_owned(), false);
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_owned(), true)
}

/// Convert one CloudWatch event into the normalized model.
pub fn to_event(
    source_id: &str,
    region: &str,
    group: &str,
    fe: &FilteredLogEvent,
) -> EvidenceEvent {
    let raw = fe.message().unwrap_or_default();
    let (raw, truncated) = truncate_utf8(raw, MAX_MESSAGE_BYTES);
    let p = parse::parse_line(&raw);
    let ids = ids::extract(p.fields.as_ref(), &raw, p.format_request_id.as_deref());
    let ts = fe.timestamp().unwrap_or_default();
    let stream = fe.log_stream_name().unwrap_or_default().to_owned();
    let event_id = fe.event_id().map(str::to_owned).unwrap_or_else(|| {
        // Synthesized: stable for the same content (CloudWatch normally sends eventId).
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in group
            .bytes()
            .chain(stream.bytes())
            .chain(ts.to_le_bytes())
            .chain(raw.bytes())
        {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        format!("syn-{h:016x}")
    });
    EvidenceEvent {
        source_id: source_id.to_owned(),
        event_id: event_id.clone(),
        timestamp_ms: ts,
        ts_provenance: TsProvenance::SourceTimestamp,
        ingestion_ms: fe.ingestion_time(),
        level: p.level,
        message: p.message,
        truncated,
        fields: p.fields,
        stream: stream.clone(),
        group: group.to_owned(),
        raw_ref: RawRef::CloudWatch {
            region: region.to_owned(),
            group: group.to_owned(),
            stream,
            event_id,
            ts_ms: ts,
        },
        ids,
        joined: 1,
    }
}

struct Shared {
    sent: AtomicU64,
    received: AtomicU64,
    api_calls: AtomicU32,
    pages: AtomicU32,
    truncated: AtomicBool,
    limit_hit: std::sync::Mutex<Option<String>>,
}

impl Shared {
    fn hit(&self, why: &str) {
        self.truncated.store(true, Ordering::SeqCst);
        if let Ok(mut g) = self.limit_hit.lock() {
            g.get_or_insert_with(|| why.to_owned());
        }
    }
}

impl CloudWatchSource {
    async fn query_group(
        &self,
        group: String,
        req: &QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
        shared: Arc<Shared>,
        started: Instant,
    ) -> Result<(), SourceError> {
        // Newest slice first, so that when a limit stops the query, the events
        // kept are the most recent ones (what an investigator usually needs).
        for (slice_start, slice_end) in slices(req.range.start_ms, req.range.end_ms) {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let mut token: Option<String> = None;
            loop {
                if cancel.is_cancelled() {
                    return Ok(());
                }
                if started.elapsed().as_millis() as u64 >= req.max_duration_ms {
                    shared.hit("max duration (older events not fetched)");
                    cancel.cancel();
                    return Ok(());
                }
                if shared.api_calls.fetch_add(1, Ordering::SeqCst) >= req.max_api_calls {
                    shared.hit("max API calls (older events not fetched)");
                    cancel.cancel();
                    return Ok(());
                }
                let page = tokio::select! {
                    _ = cancel.cancelled() => return Ok(()),
                    r = self.api.filter_log_events(
                        &group, slice_start, slice_end,
                        req.filter.native_pattern.as_deref(), PAGE_LIMIT, token.take(),
                    ) => r?,
                };
                shared.pages.fetch_add(1, Ordering::Relaxed);
                let mut batch = Vec::with_capacity(BATCH);
                for fe in page.events() {
                    shared.received.fetch_add(1, Ordering::Relaxed);
                    let ev = to_event(&self.id, self.api.region(), &group, fe);
                    if !local_match(&req.filter, &ev) {
                        continue;
                    }
                    if shared.sent.fetch_add(1, Ordering::SeqCst) >= req.max_events as u64 {
                        shared.sent.fetch_sub(1, Ordering::SeqCst);
                        shared.hit("max events (older events not fetched)");
                        cancel.cancel();
                        break;
                    }
                    batch.push(ev);
                    if batch.len() >= BATCH {
                        sink.send(std::mem::take(&mut batch))
                            .await
                            .map_err(|_| SourceError::SinkClosed)?;
                    }
                }
                if !batch.is_empty() {
                    sink.send(batch)
                        .await
                        .map_err(|_| SourceError::SinkClosed)?;
                }
                match page.next_token() {
                    Some(t) if !t.is_empty() && !cancel.is_cancelled() => {
                        token = Some(t.to_owned())
                    }
                    _ => break,
                }
            }
        }
        Ok(())
    }
}

/// Split a range into time slices, newest first. Ranges up to one hour are one slice;
/// longer ranges get up to 12 slices of at least 15 minutes.
pub fn slices(start_ms: i64, end_ms: i64) -> Vec<(i64, i64)> {
    let dur = end_ms - start_ms;
    if dur <= 3_600_000 {
        return vec![(start_ms, end_ms)];
    }
    let size = (dur / 12).max(15 * 60_000);
    let mut out = Vec::new();
    let mut hi = end_ms;
    while hi > start_ms {
        let lo = (hi - size).max(start_ms);
        out.push((lo, hi));
        hi = lo;
    }
    out
}

impl EvidenceSource for CloudWatchSource {
    fn source_id(&self) -> &str {
        &self.id
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            historical_query: true,
            live_tail: true, // follow mode (polling with overlap + dedup)
            full_text_search: true,
            native_query: true, // filter patterns; Logs Insights via `insights`
            supports_pagination: true,
            supports_time_range: true,
            rate_limited: true,
        }
    }

    fn estimate_cost<'a>(
        &'a self,
        _req: &'a QueryRequest,
    ) -> BoxFuture<'a, Result<CostEstimate, SourceError>> {
        Box::pin(async { Ok(filter_events_cost_note()) })
    }

    fn query<'a>(
        &'a self,
        req: QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<QueryOutcome, SourceError>> {
        Box::pin(async move {
            if req.streams.is_empty() {
                return Err(SourceError::Invalid("select at least one log group".into()));
            }
            if req.range.end_ms <= req.range.start_ms {
                return Err(SourceError::Invalid("time range is empty".into()));
            }
            let started = Instant::now();
            let user_cancel = cancel.clone();
            let inner = cancel.child_token();
            let shared = Arc::new(Shared {
                sent: AtomicU64::new(0),
                received: AtomicU64::new(0),
                api_calls: AtomicU32::new(0),
                pages: AtomicU32::new(0),
                truncated: AtomicBool::new(false),
                limit_hit: std::sync::Mutex::new(None),
            });
            let results: Vec<Result<(), SourceError>> = stream::iter(req.streams.clone())
                .map(|g| {
                    self.query_group(
                        g,
                        &req,
                        sink.clone(),
                        inner.clone(),
                        shared.clone(),
                        started,
                    )
                })
                .buffer_unordered(GROUP_CONCURRENCY)
                .collect()
                .await;
            let mut warnings = Vec::new();
            let mut errors = 0;
            for r in &results {
                if let Err(e) = r {
                    errors += 1;
                    warnings.push(e.to_string());
                }
            }
            if errors == results.len() {
                if let Some(Err(e)) = results.into_iter().next() {
                    return Err(e);
                }
            }
            let completeness =
                if user_cancel.is_cancelled() && !shared.truncated.load(Ordering::SeqCst) {
                    Completeness::Cancelled
                } else if shared.truncated.load(Ordering::SeqCst) {
                    Completeness::Truncated {
                        limit: shared
                            .limit_hit
                            .lock()
                            .ok()
                            .and_then(|g| g.clone())
                            .unwrap_or_default(),
                    }
                } else {
                    Completeness::Complete
                };
            Ok(QueryOutcome {
                completeness,
                stats: QueryStats {
                    api_calls: shared
                        .api_calls
                        .load(Ordering::SeqCst)
                        .min(req.max_api_calls),
                    pages: shared.pages.load(Ordering::SeqCst),
                    events_received: shared.received.load(Ordering::SeqCst),
                    events_after_local_filter: shared.sent.load(Ordering::SeqCst),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                },
                warnings,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::slices;

    #[test]
    fn slices_cover_the_range_newest_first_without_overlap() {
        assert_eq!(slices(0, 3_600_000), vec![(0, 3_600_000)]);
        let s = slices(0, 24 * 3_600_000);
        assert_eq!(s.len(), 12);
        assert_eq!(s[0].1, 24 * 3_600_000);
        assert_eq!(s.last().map(|x| x.0), Some(0));
        assert!(
            s.windows(2).all(|w| w[0].0 == w[1].1),
            "contiguous, no gaps or overlaps"
        );
    }
}
