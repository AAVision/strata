//! Grafana Loki as an evidence source, either directly (`https://loki:3100`)
//! or through Grafana's datasource proxy
//! (`https://grafana/api/datasources/proxy/uid/<uid>`).
//!
//! Only these read-only GET endpoints are ever called ([`ALLOWED_PATHS`]):
//! `/ready`, `/loki/api/v1/labels`, `/loki/api/v1/label/<name>/values`,
//! `/loki/api/v1/index/stats`, `/loki/api/v1/query_range`.
//!
//! Pagination walks forward in time; entries at exactly the last timestamp of
//! a full page are deduplicated by (labels hash, ts, line hash).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use strata_evidence_sources::build::{LineMeta, event_from_line, fnv};
use strata_evidence_sources::contract::ReadCounter;
use strata_evidence_sources::source::local_match;
use strata_evidence_sources::{
    Capabilities, Completeness, CostEstimate, CostKind, EventSink, EvidenceSource, QueryOutcome,
    QueryRequest, QueryStats, RawRef, SourceError,
};
use tokio_util::sync::CancellationToken;

/// Path suffixes the adapter may request (appended to the base URL).
pub const ALLOWED_PATHS: [&str; 5] = [
    "/ready",
    "/loki/api/v1/labels",
    "/loki/api/v1/label/",
    "/loki/api/v1/index/stats",
    "/loki/api/v1/query_range",
];

#[derive(Debug, Clone, Default)]
pub enum Auth {
    #[default]
    None,
    Basic {
        user: String,
        password: SecretString,
    },
    /// Grafana service-account token or a gateway token.
    Bearer(SecretString),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LokiConfig {
    pub name: String,
    /// Loki base URL, or a Grafana datasource proxy URL.
    pub base_url: String,
    /// Multi-tenant Loki: `X-Scope-OrgID`.
    #[serde(default)]
    pub tenant: Option<String>,
    /// Entries per request (Loki's own limit is usually 5000).
    #[serde(default = "default_page")]
    pub page_size: u32,
}

fn default_page() -> u32 {
    1000
}

#[derive(Debug, Clone)]
pub struct LokiSource {
    cfg: LokiConfig,
    base: url::Url,
    /// Base path without a trailing slash ("" for a bare host).
    base_path: String,
    auth: Auth,
    http: reqwest::Client,
    pub reads: ReadCounter,
    /// Every path requested (for the allow-list test).
    pub calls: Arc<std::sync::Mutex<Vec<String>>>,
}

fn is_loopback(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Escape a string for a LogQL double-quoted literal.
pub fn logql_string(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            _ => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Build the LogQL for one stream selector. `native` (a pipeline such as
/// `|= "x" | json`) is appended verbatim; the text filter becomes `|= "…"`.
pub fn build_query(
    selector: &str,
    text: Option<&str>,
    native: Option<&str>,
) -> Result<String, SourceError> {
    let sel = selector.trim();
    if !(sel.starts_with('{') && sel.contains('}')) {
        return Err(SourceError::Invalid(format!(
            "a Loki stream selector looks like {{app=\"shop\"}}; got {sel:?} (metric queries are not log sources)"
        )));
    }
    let mut q = sel.to_owned();
    if let Some(n) = native.filter(|n| !n.trim().is_empty()) {
        q.push(' ');
        q.push_str(n.trim());
    }
    if let Some(t) = text.filter(|t| !t.is_empty()) {
        q.push_str(" |= ");
        q.push_str(&logql_string(t));
    }
    Ok(q)
}

#[derive(Debug, Deserialize)]
struct Resp<T> {
    status: String,
    data: T,
}

#[derive(Debug, Deserialize)]
struct RangeData {
    #[serde(rename = "resultType")]
    result_type: String,
    result: Vec<StreamResult>,
}

#[derive(Debug, Deserialize)]
struct StreamResult {
    stream: BTreeMap<String, String>,
    values: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IndexStats {
    pub streams: u64,
    pub chunks: u64,
    pub entries: u64,
    pub bytes: u64,
}

fn labels_text(l: &BTreeMap<String, String>) -> String {
    let parts: Vec<String> = l
        .iter()
        .map(|(k, v)| format!("{k}={}", logql_string(v)))
        .collect();
    format!("{{{}}}", parts.join(", "))
}

impl LokiSource {
    pub fn new(cfg: LokiConfig, auth: Auth) -> Result<Self, SourceError> {
        let mut base = url::Url::parse(cfg.base_url.trim())
            .map_err(|e| SourceError::Invalid(format!("Loki URL: {e}")))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(SourceError::Invalid("Loki URL must be http(s)".into()));
        }
        if base.scheme() == "http" && !is_loopback(&base) && !matches!(auth, Auth::None) {
            return Err(SourceError::Invalid(
                "refusing to send credentials over plain http to a non-local host; use https"
                    .into(),
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(SourceError::Invalid(
                "put credentials in the auth settings, not in the URL".into(),
            ));
        }
        let base_path = base.path().trim_end_matches('/').to_owned();
        base.set_query(None);
        base.set_fragment(None);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("strata/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| SourceError::Service(e.to_string()))?;
        Ok(Self {
            cfg,
            base,
            base_path,
            auth,
            http,
            reads: ReadCounter::default(),
            calls: Arc::default(),
        })
    }

    pub fn config(&self) -> &LokiConfig {
        &self.cfg
    }

    fn url(&self, path: &str) -> Result<url::Url, SourceError> {
        if !ALLOWED_PATHS
            .iter()
            .any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)))
        {
            return Err(SourceError::Invalid(format!(
                "path {path} is not on the read-only allow-list"
            )));
        }
        let mut u = self.base.clone();
        u.set_path(&format!("{}{}", self.base_path, path));
        Ok(u)
    }

    async fn get<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, SourceError> {
        let u = self.url(path)?;
        if let Ok(mut c) = self.calls.lock() {
            c.push(path.to_owned());
        }
        let mut req = self.http.get(u).query(query);
        if let Some(t) = &self.cfg.tenant {
            req = req.header("X-Scope-OrgID", t);
        }
        req = match &self.auth {
            Auth::None => req,
            Auth::Basic { user, password } => req.basic_auth(user, Some(password.expose_secret())),
            Auth::Bearer(t) => req.bearer_auth(t.expose_secret()),
        };
        let mut attempt = 0;
        loop {
            let resp = req
                .try_clone()
                .ok_or_else(|| SourceError::Service("request not clonable".into()))?
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) if attempt < 2 && (e.is_timeout() || e.is_connect()) => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(300 * attempt)).await;
                    continue;
                }
                Err(e) => return Err(SourceError::Service(format!("Loki unreachable: {e}"))),
            };
            let status = resp.status();
            if status.as_u16() == 429 || status.is_server_error() {
                if attempt < 3 {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(500 * (1 << attempt))).await;
                    continue;
                }
                return Err(if status.as_u16() == 429 {
                    SourceError::Throttled(format!("Loki returned 429 after {attempt} retries"))
                } else {
                    SourceError::Service(format!("Loki returned {status}"))
                });
            }
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(SourceError::AccessDenied(format!(
                    "Loki returned {status}: check the token / tenant"
                )));
            }
            let body = resp
                .text()
                .await
                .map_err(|e| SourceError::Service(e.to_string()))?;
            if !status.is_success() {
                let snippet: String = body.chars().take(300).collect();
                return Err(SourceError::Invalid(format!(
                    "Loki returned {status}: {snippet}"
                )));
            }
            return serde_json::from_str(&body)
                .map_err(|e| SourceError::Service(format!("unexpected Loki response: {e}")));
        }
    }

    /// `/ready` (plain text) — reachability only.
    pub async fn validate(&self) -> Result<String, SourceError> {
        let u = self.url("/ready")?;
        if let Ok(mut c) = self.calls.lock() {
            c.push("/ready".into());
        }
        let mut req = self.http.get(u);
        if let Some(t) = &self.cfg.tenant {
            req = req.header("X-Scope-OrgID", t);
        }
        req = match &self.auth {
            Auth::None => req,
            Auth::Basic { user, password } => req.basic_auth(user, Some(password.expose_secret())),
            Auth::Bearer(t) => req.bearer_auth(t.expose_secret()),
        };
        let r = req
            .send()
            .await
            .map_err(|e| SourceError::Service(format!("Loki unreachable: {e}")))?;
        let status = r.status();
        let body: String = r
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect();
        if status.is_success() {
            Ok(body.trim().to_owned())
        } else if status.as_u16() == 401 || status.as_u16() == 403 {
            Err(SourceError::AccessDenied(format!("{status}")))
        } else {
            Err(SourceError::Service(format!("{status}: {body}")))
        }
    }

    pub async fn labels(&self, start_ms: i64, end_ms: i64) -> Result<Vec<String>, SourceError> {
        let r: Resp<Vec<String>> = self
            .get(
                "/loki/api/v1/labels",
                &[
                    ("start", (start_ms * 1_000_000).to_string()),
                    ("end", (end_ms * 1_000_000).to_string()),
                ],
            )
            .await?;
        Ok(r.data)
    }

    pub async fn label_values(
        &self,
        name: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<String>, SourceError> {
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.is_empty() {
            return Err(SourceError::Invalid(format!("label name {name:?}")));
        }
        let r: Resp<Vec<String>> = self
            .get(
                &format!("/loki/api/v1/label/{name}/values"),
                &[
                    ("start", (start_ms * 1_000_000).to_string()),
                    ("end", (end_ms * 1_000_000).to_string()),
                ],
            )
            .await?;
        Ok(r.data)
    }

    /// Index statistics for a selector (no log data is read).
    pub async fn index_stats(
        &self,
        selector: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<IndexStats, SourceError> {
        self.get(
            "/loki/api/v1/index/stats",
            &[
                ("query", selector.to_owned()),
                ("start", (start_ms * 1_000_000).to_string()),
                ("end", (end_ms * 1_000_000).to_string()),
            ],
        )
        .await
    }

    async fn run(
        &self,
        req: QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> Result<QueryOutcome, SourceError> {
        let started = Instant::now();
        let mut stats = QueryStats::default();
        let mut warnings = Vec::new();
        let mut sent = 0usize;
        if req.streams.is_empty() {
            return Err(SourceError::Invalid(
                "give at least one stream selector, e.g. {app=\"shop\"}".into(),
            ));
        }
        let end_ns = (req.range.end_ms as i128) * 1_000_000;
        for selector in &req.streams {
            let q = build_query(
                selector,
                req.filter.text.as_deref(),
                req.filter.native_pattern.as_deref(),
            )?;
            let mut start_ns: i128 = (req.range.start_ms as i128) * 1_000_000;
            let mut seen_at_edge: HashSet<(u64, u64)> = HashSet::new();
            let mut edge_ts: i128 = i128::MIN;
            loop {
                if cancel.is_cancelled() {
                    return Ok(QueryOutcome {
                        completeness: Completeness::Cancelled,
                        stats,
                        warnings,
                    });
                }
                if req.max_api_calls > 0 && stats.api_calls >= req.max_api_calls {
                    return Ok(QueryOutcome {
                        completeness: Completeness::Truncated {
                            limit: "max_api_calls".into(),
                        },
                        stats,
                        warnings,
                    });
                }
                if req.max_duration_ms > 0
                    && started.elapsed().as_millis() as u64 > req.max_duration_ms
                {
                    return Ok(QueryOutcome {
                        completeness: Completeness::Truncated {
                            limit: "max_duration".into(),
                        },
                        stats,
                        warnings,
                    });
                }
                let page: Resp<RangeData> = self
                    .get(
                        "/loki/api/v1/query_range",
                        &[
                            ("query", q.clone()),
                            ("start", start_ns.to_string()),
                            ("end", end_ns.to_string()),
                            ("limit", self.cfg.page_size.to_string()),
                            ("direction", "forward".into()),
                        ],
                    )
                    .await?;
                self.reads.0.fetch_add(1, Ordering::Relaxed);
                stats.api_calls += 1;
                stats.pages += 1;
                if page.status != "success" || page.data.result_type != "streams" {
                    return Err(SourceError::Invalid(format!(
                        "Loki answered resultType={} (status {}); only log queries are supported",
                        page.data.result_type, page.status
                    )));
                }
                let mut entries: Vec<(i128, u64, String, String)> = Vec::new();
                for sr in &page.data.result {
                    let lt = labels_text(&sr.stream);
                    let lh = fnv(&[lt.as_bytes()]);
                    for (ts, line) in &sr.values {
                        let Ok(t) = ts.parse::<i128>() else { continue };
                        entries.push((t, lh, lt.clone(), line.clone()));
                    }
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                let full = entries.len() as u32 >= self.cfg.page_size;
                let new_edge = entries.last().map_or(edge_ts, |e| e.0);
                let mut new_seen: HashSet<(u64, u64)> = if new_edge == edge_ts {
                    seen_at_edge.clone()
                } else {
                    HashSet::new()
                };
                let mut batch = Vec::new();
                for (t, lh, lt, line) in entries {
                    let line_hash = fnv(&[line.as_bytes()]);
                    if t == new_edge {
                        new_seen.insert((lh, line_hash));
                    }
                    // Already emitted on the previous page (same instant, same line).
                    if t < edge_ts || (t == edge_ts && seen_at_edge.contains(&(lh, line_hash))) {
                        continue;
                    }
                    stats.events_received += 1;
                    let ev = event_from_line(
                        &line,
                        LineMeta {
                            source_id: self.source_id(),
                            event_id: format!("loki-{lh:016x}-{t}-{line_hash:016x}"),
                            stream: &lt,
                            group: &self.cfg.name,
                            raw_ref: RawRef::Loki {
                                endpoint: self.cfg.name.clone(),
                                labels_hash: lh,
                                ts_ns: t.to_string(),
                                line_hash,
                            },
                            source_ts_ms: Some((t / 1_000_000) as i64),
                            fallback_ts_ms: (t / 1_000_000) as i64,
                            ingestion_ms: None,
                        },
                    );
                    if !local_match(&req.filter, &ev) {
                        continue;
                    }
                    if sent >= req.max_events {
                        if !batch.is_empty() {
                            sink.send(std::mem::take(&mut batch))
                                .await
                                .map_err(|_| SourceError::SinkClosed)?;
                        }
                        return Ok(QueryOutcome {
                            completeness: Completeness::Truncated {
                                limit: "max_events".into(),
                            },
                            stats,
                            warnings,
                        });
                    }
                    sent += 1;
                    stats.events_after_local_filter += 1;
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
                if !full {
                    break;
                }
                if new_edge == edge_ts && new_seen.len() == seen_at_edge.len() {
                    // A full page with nothing new: more than page_size lines share one instant.
                    warnings.push(format!(
                        "{selector}: more than {} entries share timestamp {edge_ts} ns; some at that instant may be missing",
                        self.cfg.page_size
                    ));
                    start_ns = edge_ts + 1;
                    edge_ts = i128::MIN;
                    seen_at_edge.clear();
                    continue;
                }
                // Next page starts at the edge instant (inclusive); duplicates there are skipped.
                edge_ts = new_edge;
                seen_at_edge = new_seen;
                start_ns = new_edge;
            }
        }
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(QueryOutcome {
            completeness: Completeness::Complete,
            stats,
            warnings,
        })
    }
}

impl EvidenceSource for LokiSource {
    fn source_id(&self) -> &str {
        &self.cfg.name
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            historical_query: true,
            live_tail: false,
            full_text_search: true,
            native_query: true,
            supports_pagination: true,
            supports_time_range: true,
            rate_limited: true,
        }
    }

    fn estimate_cost<'a>(
        &'a self,
        req: &'a QueryRequest,
    ) -> BoxFuture<'a, Result<CostEstimate, SourceError>> {
        Box::pin(async move {
            let mut bytes = 0u64;
            let mut known = true;
            for s in &req.streams {
                match self
                    .index_stats(s, req.range.start_ms, req.range.end_ms)
                    .await
                {
                    Ok(st) => bytes += st.bytes,
                    Err(_) => known = false,
                }
            }
            Ok(CostEstimate {
                kind: if known && !req.streams.is_empty() {
                    CostKind::Rough
                } else {
                    CostKind::Unknown
                },
                bytes: known.then_some(bytes),
                usd_low: None,
                usd_high: None,
                note: if known {
                    "from /loki/api/v1/index/stats (index metadata, no log data read); line filters are applied by Loki after selection, so this is the selected volume, not the matched volume".into()
                } else {
                    "index stats not available on this Loki/Grafana; volume unknown".into()
                },
            })
        })
    }

    fn query<'a>(
        &'a self,
        req: QueryRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<QueryOutcome, SourceError>> {
        Box::pin(self.run(req, sink, cancel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_and_urls() {
        assert_eq!(
            build_query("{app=\"shop\"}", Some("say \"hi\""), None).expect("q"),
            "{app=\"shop\"} |= \"say \\\"hi\\\"\""
        );
        assert_eq!(
            build_query("{app=\"shop\"}", None, Some("| json")).expect("q"),
            "{app=\"shop\"} | json"
        );
        assert!(build_query("rate({app=\"x\"}[5m])", None, None).is_err());
        let s = LokiSource::new(
            LokiConfig {
                name: "l".into(),
                base_url: "https://g.example/api/datasources/proxy/uid/abc/".into(),
                tenant: None,
                page_size: 10,
            },
            Auth::None,
        )
        .expect("src");
        assert_eq!(
            s.url("/loki/api/v1/labels").expect("u").as_str(),
            "https://g.example/api/datasources/proxy/uid/abc/loki/api/v1/labels"
        );
        assert!(s.url("/loki/api/v1/push").is_err());
        assert!(s.url("/loki/api/v1/delete").is_err());
        assert!(
            LokiSource::new(
                LokiConfig {
                    name: "l".into(),
                    base_url: "http://loki.lan:3100".into(),
                    tenant: None,
                    page_size: 10
                },
                Auth::Bearer("t".to_owned().into())
            )
            .is_err()
        );
        assert!(
            LokiSource::new(
                LokiConfig {
                    name: "l".into(),
                    base_url: "http://127.0.0.1:3100".into(),
                    tenant: None,
                    page_size: 10
                },
                Auth::Bearer("t".to_owned().into())
            )
            .is_ok()
        );
        assert!(
            LokiSource::new(
                LokiConfig {
                    name: "l".into(),
                    base_url: "https://u:p@loki".into(),
                    tenant: None,
                    page_size: 10
                },
                Auth::None
            )
            .is_err()
        );
    }
}
