use std::io::Write;
use std::sync::atomic::Ordering;

use serde_json::json;
use strata_evidence_sources::contract::run_all;
use strata_evidence_sources::{CommonFilter, IdKind, Level, QueryRequest, TimeRange};
use strata_source_otel::{OtlpFileSource, Receiver};

fn logs_doc(base_ns: u64, n: usize) -> serde_json::Value {
    let records: Vec<_> = (0..n)
        .map(|i| {
            json!({
                "timeUnixNano": (base_ns + i as u64 * 1_000_000).to_string(),
                "severityNumber": if i % 4 == 0 { 17 } else { 9 },
                "severityText": if i % 4 == 0 { "ERROR" } else { "INFO" },
                "body": {"stringValue": format!("charge order {i}")},
                "attributes": [{"key": "order_id", "value": {"intValue": (500 + i).to_string()}}, {"key": "http.route", "value": {"stringValue": "/api/charge"}}],
                "traceId": "4BF92F3577B34DA6A3CE929D0E0E4736",
                "spanId": "00F067AA0BA902B7"
            })
        })
        .collect();
    json!({"resourceLogs": [{"resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "shop-api"}}]},
        "scopeLogs": [{"scope": {"name": "shop"}, "logRecords": records}]}]})
}

fn spans_doc(base_ns: u64) -> serde_json::Value {
    json!({"resourceSpans": [{"resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "shop-api"}}]},
    "scopeSpans": [{"spans": [
        {"traceId": "4bf92f3577b34da6a3ce929d0e0e4736", "spanId": "1111111111111111", "name": "POST /api/charge",
         "startTimeUnixNano": base_ns.to_string(), "endTimeUnixNano": (base_ns + 25_000_000).to_string(),
         "attributes": [{"key": "customer_id", "value": {"stringValue": "c-42"}}], "status": {"code": 2, "message": "card declined"}},
        {"traceId": "4bf92f3577b34da6a3ce929d0e0e4736", "spanId": "2222222222222222", "parentSpanId": "1111111111111111", "name": "SELECT shop.orders",
         "startTimeUnixNano": (base_ns + 1_000_000).to_string(), "endTimeUnixNano": (base_ns + 3_000_000).to_string(), "status": {}}
    ]}]}]})
}

fn req() -> QueryRequest {
    QueryRequest {
        streams: vec![],
        range: TimeRange {
            start_ms: 0,
            end_ms: i64::MAX,
        },
        filter: CommonFilter::default(),
        max_events: 10_000,
        max_api_calls: 0,
        max_duration_ms: 0,
    }
}

#[tokio::test]
async fn files_ndjson_and_pretty_documents() {
    let dir = std::env::temp_dir().join(format!("strata-otel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let nd = dir.join("otel.ndjson");
    let mut f = std::fs::File::create(&nd).expect("f");
    writeln!(f, "{}", logs_doc(1_700_000_000_000_000_000, 20)).expect("w");
    writeln!(f, "{}", spans_doc(1_700_000_001_000_000_000)).expect("w");
    writeln!(f, "not json").expect("w");
    let pretty = dir.join("one.json");
    std::fs::write(
        &pretty,
        serde_json::to_string_pretty(&logs_doc(1_700_000_002_000_000_000, 5)).expect("j"),
    )
    .expect("w");

    let src = OtlpFileSource::new("otel-files", vec![nd, pretty]).expect("src");
    let (events, warnings) = src.read_all().expect("read");
    assert_eq!(events.len(), 20 + 2 + 5);
    assert!(warnings.iter().any(|w| w.contains("not JSON")));
    let e = &events[0];
    assert_eq!(e.stream, "shop-api");
    assert_eq!(e.level, Some(Level::Error));
    assert!(
        e.ids
            .iter()
            .any(|i| i.kind == IdKind::Trace && i.value == "4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert!(
        e.ids
            .iter()
            .any(|i| i.kind == IdKind::Span && i.value == "00f067aa0ba902b7")
    );
    assert!(
        e.ids
            .iter()
            .any(|i| i.kind == IdKind::Entity("order".into()) && i.value == "500")
    );
    let span = events
        .iter()
        .find(|e| e.message.starts_with("span POST /api/charge"))
        .expect("span");
    assert_eq!(span.level, Some(Level::Error));
    assert!(span.message.contains("25.0 ms") && span.message.contains("card declined"));
    assert!(span.ids.iter().any(|i| i.value == "c-42"));

    let report = run_all(&src, req(), &src.reads, true)
        .await
        .expect("contract");
    assert_eq!(report.events, 27, "{:?}", report.checks);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn receiver_is_loopback_only_and_accepts_json() {
    assert!(
        Receiver::bind("r", "0.0.0.0:0".parse().expect("addr"))
            .await
            .is_err()
    );
    assert!(
        Receiver::bind("r", "192.168.1.10:4318".parse().expect("addr"))
            .await
            .is_err()
    );

    let r = Receiver::bind("otel-recv", "127.0.0.1:0".parse().expect("addr"))
        .await
        .expect("bind");
    let addr = r.local_addr().expect("addr");
    let received = r.received.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let cancel = tokio_util::sync::CancellationToken::new();
    let h = tokio::spawn(r.serve(tx, cancel.clone()));
    let http = reqwest::Client::new();
    let ok = http
        .post(format!("http://{addr}/v1/logs"))
        .json(&logs_doc(1_700_000_000_000_000_000, 3))
        .send()
        .await
        .expect("post");
    assert_eq!(ok.status().as_u16(), 200);
    let ok = http
        .post(format!("http://{addr}/v1/traces"))
        .json(&spans_doc(1_700_000_000_000_000_000))
        .send()
        .await
        .expect("post");
    assert_eq!(ok.status().as_u16(), 200);
    let proto = http
        .post(format!("http://{addr}/v1/logs"))
        .header("content-type", "application/x-protobuf")
        .body(vec![1u8, 2, 3])
        .send()
        .await
        .expect("post");
    assert_eq!(proto.status().as_u16(), 415);
    let get = http
        .get(format!("http://{addr}/v1/logs"))
        .send()
        .await
        .expect("get");
    assert_eq!(get.status().as_u16(), 404);
    let big = http
        .post(format!("http://{addr}/v1/logs"))
        .header("content-type", "application/json")
        .body(vec![b' '; 5 * 1024 * 1024])
        .send()
        .await
        .expect("post");
    assert_eq!(big.status().as_u16(), 413);
    let a = rx.recv().await.expect("batch");
    let b = rx.recv().await.expect("batch");
    assert_eq!(a.len() + b.len(), 5);
    assert_eq!(received.load(Ordering::Relaxed), 5);
    cancel.cancel();
    h.await.expect("join").expect("serve");
}
