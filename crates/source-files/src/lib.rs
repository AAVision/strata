//! Local log files as an evidence source. Plain text and gzip (`.gz`), one
//! event per line; multi-line joining happens downstream like for every source.
//!
//! Events come out in file order, which is not guaranteed to be timestamp
//! order (several writers, clock skew); consumers sort.
//!
//! Files are only ever opened for reading. Lines longer than [`MAX_LINE`] are
//! cut and flagged; invalid UTF-8 is replaced and flagged, never dropped.
#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use futures::future::BoxFuture;
use strata_evidence_sources::build::{LineMeta, event_from_line, fnv};
use strata_evidence_sources::contract::ReadCounter;
use strata_evidence_sources::source::local_match;
use strata_evidence_sources::{
    Capabilities, Completeness, CostEstimate, CostKind, EventSink, EvidenceSource, QueryOutcome,
    QueryRequest, QueryStats, RawRef, SourceError,
};
use tokio_util::sync::CancellationToken;

/// Longest line kept (bytes); the rest of the line is skipped.
pub const MAX_LINE: usize = 256 * 1024;
const BATCH: usize = 1000;

#[derive(Debug, Clone)]
pub struct FileSource {
    id: String,
    paths: Vec<PathBuf>,
    /// Incremented per data read (lines), for the contract suite.
    pub reads: ReadCounter,
}

/// Expand directories (one level, sorted) and keep regular files.
pub fn expand(paths: &[PathBuf]) -> Result<Vec<PathBuf>, SourceError> {
    let mut out = Vec::new();
    for p in paths {
        let md = std::fs::metadata(p)
            .map_err(|e| SourceError::NotFound(format!("{}: {e}", p.display())))?;
        if md.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(p)
                .map_err(|e| SourceError::Invalid(format!("{}: {e}", p.display())))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file())
                .collect();
            entries.sort();
            out.extend(entries);
        } else if md.is_file() {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        return Err(SourceError::NotFound("no files to read".into()));
    }
    Ok(out)
}

impl FileSource {
    pub fn new(id: impl Into<String>, paths: Vec<PathBuf>) -> Result<Self, SourceError> {
        Ok(Self {
            id: id.into(),
            paths: expand(&paths)?,
            reads: ReadCounter::default(),
        })
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

fn open(p: &Path) -> std::io::Result<Box<dyn BufRead + Send>> {
    let f = File::open(p)?;
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gz")) {
        Ok(Box::new(BufReader::new(flate2::read::MultiGzDecoder::new(
            f,
        ))))
    } else {
        Ok(Box::new(BufReader::new(f)))
    }
}

/// Read one line of at most `MAX_LINE` bytes; returns (bytes consumed, truncated) or None at EOF.
fn read_line(r: &mut dyn BufRead, buf: &mut Vec<u8>) -> std::io::Result<Option<(usize, bool)>> {
    buf.clear();
    let mut consumed = 0usize;
    let mut truncated = false;
    loop {
        let avail = r.fill_buf()?;
        if avail.is_empty() {
            return Ok(if consumed == 0 {
                None
            } else {
                Some((consumed, truncated))
            });
        }
        let (chunk, done) = match avail.iter().position(|b| *b == b'\n') {
            Some(i) => (&avail[..=i], true),
            None => (avail, false),
        };
        let take = chunk.len();
        let room = MAX_LINE.saturating_sub(buf.len());
        if room > 0 {
            buf.extend_from_slice(&chunk[..take.min(room)]);
        }
        if take > room {
            truncated = true;
        }
        r.consume(take);
        consumed += take;
        if done {
            return Ok(Some((consumed, truncated)));
        }
    }
}

struct Run {
    sent: usize,
    stats: QueryStats,
    warnings: Vec<String>,
}

fn run(
    src: &FileSource,
    req: &QueryRequest,
    sink: &EventSink,
    cancel: &CancellationToken,
) -> Result<(Completeness, Run), SourceError> {
    let started = Instant::now();
    let mut st = Run {
        sent: 0,
        stats: QueryStats::default(),
        warnings: Vec::new(),
    };
    let mut batch = Vec::with_capacity(BATCH);
    let mut buf = Vec::with_capacity(4096);
    let flush = |batch: &mut Vec<_>| -> Result<(), SourceError> {
        if batch.is_empty() {
            return Ok(());
        }
        sink.blocking_send(std::mem::take(batch))
            .map_err(|_| SourceError::SinkClosed)
    };
    for path in &src.paths {
        let mut r = match open(path) {
            Ok(r) => r,
            Err(e) => {
                st.warnings.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let path_s = path.display().to_string();
        let path_hash = fnv(&[path_s.as_bytes()]);
        let mut offset: u64 = 0;
        let mut last_ts = req.range.start_ms;
        let mut line_no: u64 = 0;
        loop {
            if line_no.is_multiple_of(256) && cancel.is_cancelled() {
                flush(&mut batch)?;
                return Ok((Completeness::Cancelled, st));
            }
            if req.max_duration_ms > 0 && started.elapsed().as_millis() as u64 > req.max_duration_ms
            {
                flush(&mut batch)?;
                return Ok((
                    Completeness::Truncated {
                        limit: "max_duration".into(),
                    },
                    st,
                ));
            }
            let (n, cut) = match read_line(r.as_mut(), &mut buf) {
                Ok(Some(x)) => x,
                Ok(None) => break,
                Err(e) => {
                    st.warnings
                        .push(format!("{path_s}: read error after {offset} bytes: {e}"));
                    break;
                }
            };
            src.reads.0.fetch_add(1, Ordering::Relaxed);
            line_no += 1;
            let start = offset;
            offset += n as u64;
            while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                buf.pop();
            }
            if buf.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(&buf);
            let lossy = matches!(text, std::borrow::Cow::Owned(_));
            st.stats.events_received += 1;
            let mut ev = event_from_line(
                &text,
                LineMeta {
                    source_id: &src.id,
                    event_id: format!("f{path_hash:016x}:{start}"),
                    stream: &path_s,
                    group: "files",
                    raw_ref: RawRef::File {
                        path: path_s.clone(),
                        byte_offset: start,
                        byte_len: n.min(u32::MAX as usize) as u32,
                    },
                    source_ts_ms: None,
                    fallback_ts_ms: last_ts,
                    ingestion_ms: None,
                },
            );
            ev.truncated |= cut || lossy;
            last_ts = ev.timestamp_ms;
            if ev.timestamp_ms < req.range.start_ms
                || ev.timestamp_ms >= req.range.end_ms
                || !local_match(&req.filter, &ev)
            {
                continue;
            }
            if st.sent >= req.max_events {
                flush(&mut batch)?;
                return Ok((
                    Completeness::Truncated {
                        limit: "max_events".into(),
                    },
                    st,
                ));
            }
            st.sent += 1;
            st.stats.events_after_local_filter += 1;
            batch.push(ev);
            if batch.len() >= BATCH {
                flush(&mut batch)?;
            }
        }
        st.stats.pages += 1;
    }
    flush(&mut batch)?;
    Ok((Completeness::Complete, st))
}

impl EvidenceSource for FileSource {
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
                note: format!(
                    "{} local file(s), {bytes} bytes on disk ({}): every line is read; time and level filters apply locally",
                    self.paths.len(),
                    if self
                        .paths
                        .iter()
                        .any(|p| p.extension().is_some_and(|e| e == "gz"))
                    {
                        "gz sizes are compressed"
                    } else {
                        "uncompressed"
                    }
                ),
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
            let h = tokio::task::spawn_blocking(move || run(&me, &req, &sink, &cancel));
            let (completeness, st) = h.await.map_err(|e| SourceError::Service(e.to_string()))??;
            let mut stats = st.stats;
            stats.elapsed_ms = started.elapsed().as_millis() as u64;
            Ok(QueryOutcome {
                completeness,
                stats,
                warnings: st.warnings,
            })
        })
    }
}

/// Read one original line again (for display), by its raw reference.
pub fn fetch_raw(r: &RawRef) -> Result<Option<String>, SourceError> {
    let RawRef::File {
        path,
        byte_offset,
        byte_len,
    } = r
    else {
        return Ok(None);
    };
    let p = Path::new(path);
    let mut rd = open(p).map_err(|e| SourceError::NotFound(format!("{path}: {e}")))?;
    std::io::copy(&mut rd.by_ref().take(*byte_offset), &mut std::io::sink())
        .map_err(|e| SourceError::Service(e.to_string()))?;
    let mut buf = vec![0u8; (*byte_len as usize).min(MAX_LINE)];
    let n = rd
        .read(&mut buf)
        .map_err(|e| SourceError::Service(e.to_string()))?;
    buf.truncate(n);
    Ok(Some(String::from_utf8_lossy(&buf).trim_end().to_owned()))
}
