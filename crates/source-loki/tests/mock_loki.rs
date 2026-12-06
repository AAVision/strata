//! Loki adapter against a wiremock server: pagination with same-timestamp
//! entries across the page edge, filters, auth headers, errors, allow-list,
//! and the shared contract suite.

use serde_json::json;
use strata_evidence_sources::contract::run_all;
use strata_evidence_sources::{CommonFilter, EvidenceSource, Level, QueryRequest, TimeRange};
use strata_source_loki::{ALLOWED_PATHS, Auth, LokiConfig, LokiSource};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// 25 lines in one stream at ns timestamps 1000..; lines 10..=12 share one timestamp.
fn all_entries() -> Vec<(i128, String)> {
    let mut v = Vec::new();
    for i in 0..25i128 {
        let ts = if (10..=12).contains(&i) {
            1_700_000_000_010_000_000
        } else {
            1_700_000_000_000_000_000 + i * 1_000_000
        };
        let level = if i % 5 == 0 { "error" } else { "info" };
        v.push((
            ts,
            format!(
                r#"{{"level":"{level}","msg":"line {i}","order_id":{}}}"#,
                100 + i
            ),
        ));
    }
    v.sort_by_key(|e| e.0);
    v
}

/// Serves query_range honouring start (inclusive), limit and direction=forward.
struct Range;
impl Respond for Range {
    fn respond(&self, r: &Request) -> ResponseTemplate {
        let q: std::collections::HashMap<String, String> =
            r.url.query_pairs().into_owned().collect();
        let start: i128 = q.get("start").and_then(|s| s.parse().ok()).unwrap_or(0);
        let limit: usize = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(100);
        let text = q.get("query").cloned().unwrap_or_default();
        let needle = text
            .split("|= \"")
            .nth(1)
            .map(|s| s.trim_end_matches('"').to_owned());
        let vals: Vec<(String, String)> = all_entries()
            .into_iter()
            .filter(|(t, l)| *t >= start && needle.as_ref().is_none_or(|n| l.contains(n.as_str())))
            .take(limit)
            .map(|(t, l)| (t.to_string(), l))
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({
            "status": "success",
            "data": {"resultType": "streams", "result": [{"stream": {"app": "shop", "env": "test"}, "values": vals}]}
        }))
    }
}

async fn server() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loki/api/v1/query_range"))
        .respond_with(Range)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/loki/api/v1/index/stats"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"streams": 1, "chunks": 2, "entries": 25, "bytes": 4096})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/loki/api/v1/labels"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": "success", "data": ["app", "env"]})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/ready"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ready"))
        .mount(&s)
        .await;
    s
}

fn req() -> QueryRequest {
    QueryRequest {
        streams: vec!["{app=\"shop\"}".into()],
        range: TimeRange {
            start_ms: 1_699_999_999_000,
            end_ms: 1_700_000_100_000,
        },
        filter: CommonFilter::default(),
        max_events: 10_000,
        max_api_calls: 100,
        max_duration_ms: 0,
    }
}

async fn collect(src: &LokiSource, r: QueryRequest) -> Vec<strata_evidence_sources::EvidenceEvent> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let h = tokio::spawn(async move {
        let mut v = Vec::new();
        while let Some(b) = rx.recv().await {
            v.extend(b);
        }
        v
    });
    src.query(r, tx, Default::default()).await.expect("query");
    h.await.expect("join")
}

#[tokio::test]
async fn paginates_without_loss_or_duplicates_across_equal_timestamps() {
    let s = server().await;
    // Page size 4 puts a page edge inside the three same-timestamp lines.
    let src = LokiSource::new(
        LokiConfig {
            name: "loki-test".into(),
            base_url: s.uri(),
            tenant: None,
            page_size: 4,
        },
        Auth::None,
    )
    .expect("src");
    let ev = collect(&src, req()).await;
    let mut msgs: Vec<String> = ev.iter().map(|e| e.message.clone()).collect();
    msgs.sort();
    msgs.dedup();
    assert_eq!(ev.len(), 25, "{msgs:?}");
    assert_eq!(msgs.len(), 25);
    assert!(
        ev.iter()
            .all(|e| e.stream == "{app=\"shop\", env=\"test\"}")
    );
    assert!(ev.iter().any(|e| e.ids.iter().any(|i| i.value == "111")));
    // Only allow-listed GET paths were used.
    let calls = src.calls.lock().expect("lock").clone();
    assert!(calls.iter().all(|c| {
        ALLOWED_PATHS
            .iter()
            .any(|p| c == p || (p.ends_with('/') && c.starts_with(p)))
    }));
    for r in s.received_requests().await.expect("requests") {
        assert_eq!(r.method.as_str(), "GET");
    }
}

#[tokio::test]
async fn filters_and_contract() {
    let s = server().await;
    let src = LokiSource::new(
        LokiConfig {
            name: "loki-test".into(),
            base_url: s.uri(),
            tenant: None,
            page_size: 4,
        },
        Auth::None,
    )
    .expect("src");
    let mut r = req();
    r.filter = CommonFilter {
        min_level: Some(Level::Error),
        text: Some("line 1".into()),
        native_pattern: None,
    };
    let ev = collect(&src, r).await;
    // Server-side "|= line 1" keeps lines 1 and 10..19; level ERROR keeps 10 and 15.
    let mut m: Vec<String> = ev.iter().map(|e| e.message.clone()).collect();
    m.sort();
    assert_eq!(m, vec!["line 10", "line 15"]);

    let report = run_all(&src, req(), &src.reads, true)
        .await
        .expect("contract");
    assert_eq!(report.events, 25, "{:?}", report.checks);
}

#[tokio::test]
async fn auth_tenant_and_errors() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/loki/api/v1/labels"))
        .and(header("authorization", "Bearer tok-123"))
        .and(header("X-Scope-OrgID", "team-a"))
        .and(query_param("start", "0"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"status": "success", "data": ["app"]})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/loki/api/v1/query_range"))
        .respond_with(ResponseTemplate::new(403).set_body_string("no"))
        .mount(&s)
        .await;
    let src = LokiSource::new(
        LokiConfig {
            name: "l".into(),
            base_url: s.uri(),
            tenant: Some("team-a".into()),
            page_size: 10,
        },
        Auth::Bearer("tok-123".to_owned().into()),
    )
    .expect("src");
    assert_eq!(src.labels(0, 0).await.expect("labels"), vec!["app"]);
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let err = src
        .query(req(), tx, Default::default())
        .await
        .expect_err("403");
    assert!(err.to_string().contains("access denied"), "{err}");
    // Metric query rejected before any call.
    let mut r = req();
    r.streams = vec!["sum(rate({app=\"x\"}[1m]))".into()];
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    assert!(src.query(r, tx, Default::default()).await.is_err());
}
