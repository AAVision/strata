//! OpenTelemetry as an evidence source:
//! - [`OtlpFileSource`]: OTLP/JSON files (the Collector file exporter's NDJSON,
//!   or one pretty-printed document), logs and spans;
//! - [`Receiver`]: an opt-in OTLP/HTTP+JSON receiver that binds to loopback
//!   only (`127.0.0.1` / `::1`) and refuses anything else.
//!
//! Protobuf payloads are not supported (415); configure exporters with
//! `encoding: json` / `OTEL_EXPORTER_OTLP_PROTOCOL=http/json`.
#![forbid(unsafe_code)]

pub mod otlp;

use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use futures::future::BoxFuture;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::Value;
use strata_evidence_sources::contract::ReadCounter;
use strata_evidence_sources::source::local_match;
use strata_evidence_sources::{
    Capabilities, Completeness, CostEstimate, CostKind, EventSink, EvidenceEvent, EvidenceSource,
    QueryOutcome, QueryRequest, QueryStats, SourceError,
};
use tokio_util::sync::CancellationToken;

/// A single (non-NDJSON) OTLP document is read whole up to this size.
pub const MAX_DOC_BYTES: u64 = 64 * 1024 * 1024;
/// Request body limit for the receiver.
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct OtlpFileSource {
    id: String,
    paths: Vec<PathBuf>,
    pub reads: ReadCounter,
}

impl OtlpFileSource {
    pub fn new(id: impl Into<String>, paths: Vec<PathBuf>) -> Result<Self, SourceError> {
        for p in &paths {
            if !p.is_file() {
                return Err(SourceError::NotFound(format!(
                    "{} is not a file",
                    p.display()
                )));
            }
        }
        Ok(Self {
            id: id.into(),
            paths,
            reads: ReadCounter::default(),
        })
    }

    /// All events from all files (bounded by the files' own size limits), sorted by time.
    pub fn read_all(&self) -> Result<(Vec<EvidenceEvent>, Vec<String>), SourceError> {
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        for p in &self.paths {
            let origin = p.display().to_string();
            let f = std::fs::File::open(p)
                .map_err(|e| SourceError::NotFound(format!("{origin}: {e}")))?;
            let mut r = BufReader::new(f);
            let mut first = String::new();
            r.read_line(&mut first)
                .map_err(|e| SourceError::Service(e.to_string()))?;
            self.reads.0.fetch_add(1, Ordering::Relaxed);
            let ndjson = serde_json::from_str::<Value>(first.trim()).is_ok();
            if ndjson {
                let mut line_no = 0u64;
                let mut line = first;
                loop {
                    if !line.trim().is_empty() {
                        match serde_json::from_str::<Value>(line.trim()) {
                            Ok(doc) => {
                                let c = otlp::convert(&doc, &self.id, &origin, line_no, &mut out);
                                if c.skipped > 0 {
                                    warnings.push(format!(
                                        "{origin}:{}: {} records without timestamps skipped",
                                        line_no + 1,
                                        c.skipped
                                    ));
                                }
                            }
                            Err(e) => {
                                warnings.push(format!("{origin}:{}: not JSON ({e})", line_no + 1))
                            }
                        }
                    }
                    line_no += 1;
                    line.clear();
                    if r.read_line(&mut line)
                        .map_err(|e| SourceError::Service(e.to_string()))?
                        == 0
                    {
                        break;
                    }
                    self.reads.0.fetch_add(1, Ordering::Relaxed);
                }
            } else {
                let mut rest = String::new();
                r.take(MAX_DOC_BYTES)
                    .read_to_string(&mut rest)
                    .map_err(|e| SourceError::Service(e.to_string()))?;
                let doc: Value = serde_json::from_str(&format!("{first}{rest}"))
                    .map_err(|e| SourceError::Invalid(format!("{origin}: not OTLP/JSON ({e}); files over {MAX_DOC_BYTES} bytes must be NDJSON")))?;
                let c = otlp::convert(&doc, &self.id, &origin, 0, &mut out);
                if c.logs + c.spans == 0 {
                    warnings.push(format!("{origin}: no resourceLogs or resourceSpans found"));
                }
            }
        }
        out.sort_by_key(|e| e.timestamp_ms);
        Ok((out, warnings))
    }
}

impl EvidenceSource for OtlpFileSource {
    fn source_id(&self) -> &str {
        &self.id
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            historical_query: true,
            live_tail: false,
            full_text_search: false,
            native_query: false,
            supports_pagination: false,
            supports_time_range: true,
            rate_limited: false,
        }
    }

    fn estimate_cost<'a>(
        &'a self,
        _req: &'a QueryRequest,
    ) -> BoxFuture<'a, Result<CostEstimate, SourceError>> {
        Box::pin(async move {
            let bytes: u64 = self
                .paths
                .iter()
                .filter_map(|p| std::fs::metadata(p).ok())
                .map(|m| m.len())
                .sum();
            Ok(CostEstimate {
                kind: CostKind::NoScanCharge,
                bytes: Some(bytes),
                usd_low: None,
                usd_high: None,
                note: "local OTLP/JSON files, read fully".into(),
            })
        })
    }

    fn query<'a>(
        &'a self,
        req: QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<QueryOutcome, SourceError>> {
        let me = self.clone();
        Box::pin(async move {
            let started = Instant::now();
            if cancel.is_cancelled() {
                return Ok(QueryOutcome {
                    completeness: Completeness::Cancelled,
                    stats: QueryStats::default(),
                    warnings: vec![],
                });
            }
            let (events, warnings) = tokio::task::spawn_blocking(move || me.read_all())
                .await
                .map_err(|e| SourceError::Service(e.to_string()))??;
            let mut stats = QueryStats {
                pages: 1,
                events_received: events.len() as u64,
                ..QueryStats::default()
            };
            let mut sent = 0usize;
            let mut batch = Vec::new();
            let mut completeness = Completeness::Complete;
            for ev in events {
                if cancel.is_cancelled() {
                    completeness = Completeness::Cancelled;
                    break;
                }
                if ev.timestamp_ms < req.range.start_ms
                    || ev.timestamp_ms >= req.range.end_ms
                    || !local_match(&req.filter, &ev)
                {
                    continue;
                }
                if sent >= req.max_events {
                    completeness = Completeness::Truncated {
                        limit: "max_events".into(),
                    };
                    break;
                }
                sent += 1;
                batch.push(ev);
                if batch.len() >= 1000 {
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
            stats.events_after_local_filter = sent as u64;
            stats.elapsed_ms = started.elapsed().as_millis() as u64;
            Ok(QueryOutcome {
                completeness,
                stats,
                warnings,
            })
        })
    }
}

/// Opt-in OTLP/HTTP+JSON receiver, loopback only.
#[derive(Debug)]
pub struct Receiver {
    listener: tokio::net::TcpListener,
    id: String,
    pub received: Arc<AtomicU64>,
    pub rejected: Arc<AtomicU64>,
}

impl Receiver {
    /// Bind to a loopback address. Any other address is refused before binding.
    pub async fn bind(id: impl Into<String>, addr: SocketAddr) -> Result<Self, SourceError> {
        if !addr.ip().is_loopback() {
            return Err(SourceError::Invalid(format!(
                "the OTLP receiver only listens on loopback (127.0.0.1 or ::1); refusing {addr}"
            )));
        }
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| SourceError::Service(format!("bind {addr}: {e}")))?;
        Ok(Self {
            listener,
            id: id.into(),
            received: Arc::default(),
            rejected: Arc::default(),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, SourceError> {
        self.listener
            .local_addr()
            .map_err(|e| SourceError::Service(e.to_string()))
    }

    /// Accept until cancelled. Each request's events go to `sink`; when the
    /// consumer is full the request is answered 503 (the exporter retries), so
    /// nothing is dropped silently.
    pub async fn serve(
        self,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> Result<(), SourceError> {
        let seq = Arc::new(AtomicU64::new(0));
        loop {
            let accepted = tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                a = self.listener.accept() => a,
            };
            let (stream, peer) = match accepted {
                Ok(x) => x,
                Err(_) => continue,
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let (sink, id, seq, rec, rej) = (
                sink.clone(),
                self.id.clone(),
                seq.clone(),
                self.received.clone(),
                self.rejected.clone(),
            );
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let (sink, id, seq, rec, rej) = (
                        sink.clone(),
                        id.clone(),
                        seq.clone(),
                        rec.clone(),
                        rej.clone(),
                    );
                    async move {
                        Ok::<_, std::convert::Infallible>(
                            handle(req, sink, &id, &seq, &rec, &rej).await,
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    }
}

fn reply(code: StatusCode, body: &str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(body.to_owned())));
    *r.status_mut() = code;
    r.headers_mut().insert(
        "content-type",
        hyper::header::HeaderValue::from_static("application/json"),
    );
    r
}

async fn handle(
    req: Request<Incoming>,
    sink: EventSink,
    id: &str,
    seq: &AtomicU64,
    received: &AtomicU64,
    rejected: &AtomicU64,
) -> Response<Full<Bytes>> {
    let path = req.uri().path().to_owned();
    if req.method() != Method::POST || !(path == "/v1/logs" || path == "/v1/traces") {
        rejected.fetch_add(1, Ordering::Relaxed);
        return reply(
            StatusCode::NOT_FOUND,
            r#"{"error":"only POST /v1/logs and /v1/traces"}"#,
        );
    }
    let ct = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ct.starts_with("application/json") {
        rejected.fetch_add(1, Ordering::Relaxed);
        return reply(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            r#"{"error":"OTLP/JSON only; set the exporter protocol to http/json"}"#,
        );
    }
    let body = match Limited::new(req.into_body(), MAX_BODY_BYTES)
        .collect()
        .await
    {
        Ok(b) => b.to_bytes(),
        Err(_) => {
            rejected.fetch_add(1, Ordering::Relaxed);
            return reply(
                StatusCode::PAYLOAD_TOO_LARGE,
                r#"{"error":"body over 4 MiB"}"#,
            );
        }
    };
    let Ok(doc) = serde_json::from_slice::<Value>(&body) else {
        rejected.fetch_add(1, Ordering::Relaxed);
        return reply(StatusCode::BAD_REQUEST, r#"{"error":"invalid JSON"}"#);
    };
    let n = seq.fetch_add(1, Ordering::Relaxed);
    let mut out = Vec::new();
    otlp::convert(&doc, id, &format!("receiver{path}"), n, &mut out);
    let count = out.len() as u64;
    if !out.is_empty() {
        match sink.try_send(out) {
            Ok(()) => {}
            Err(_) => {
                rejected.fetch_add(1, Ordering::Relaxed);
                let mut r = reply(
                    StatusCode::SERVICE_UNAVAILABLE,
                    r#"{"error":"consumer busy, retry"}"#,
                );
                r.headers_mut()
                    .insert("retry-after", hyper::header::HeaderValue::from_static("1"));
                return r;
            }
        }
    }
    received.fetch_add(count, Ordering::Relaxed);
    reply(StatusCode::OK, "{}")
}
