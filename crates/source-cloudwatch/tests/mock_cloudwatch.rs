//! CloudWatch adapter against a local mock server (wiremock). No AWS account is used.
//! The mock speaks the awsJson1.1 protocol (CloudWatch Logs) and awsQuery (STS).

use std::time::Duration;

use serde_json::json;
use stratadb_evidence_sources::{
    CommonFilter, Completeness, EvidenceSource, Level, QueryRequest, TimeRange,
};
use stratadb_source_cloudwatch::config::connect;
use stratadb_source_cloudwatch::{
    ClientOptions, CloudWatchSource, CwSourceConfig, Follower, discover, insights,
};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{body_partial_json, body_string_contains, header, header_regex, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const JSON: &str = "application/x-amz-json-1.1";

fn target(op: &str) -> wiremock::matchers::HeaderExactMatcher {
    header("x-amz-target", format!("Logs_20140328.{op}").as_str())
}

fn ok(body: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_string(), JSON)
}

async fn api(server: &MockServer) -> stratadb_source_cloudwatch::api::Api {
    let cfg = CwSourceConfig {
        name: "mock".into(),
        profile: None,
        region: "us-east-1".into(),
        role_arn: None,
        credentials: stratadb_source_cloudwatch::config::CredentialMode::Chain,
    };
    let opts = ClientOptions {
        max_attempts: 4,
        adaptive_retry: false,
        initial_backoff: Duration::from_millis(1),
        operation_timeout: Duration::from_secs(10),
        endpoint_url: Some(server.uri()),
        static_test_credentials: true,
    };
    connect(&cfg, &opts).await.expect("client")
}

fn ev(id: &str, ts: i64, stream: &str, msg: &str) -> serde_json::Value {
    json!({"eventId": id, "timestamp": ts, "ingestionTime": ts + 50, "logStreamName": stream, "message": msg})
}

fn req(groups: &[&str], max_events: usize) -> QueryRequest {
    QueryRequest {
        streams: groups.iter().map(|s| (*s).to_owned()).collect(),
        range: TimeRange {
            start_ms: 0,
            end_ms: 3_600_000,
        },
        filter: CommonFilter::default(),
        max_events,
        max_api_calls: 100,
        max_duration_ms: 30_000,
    }
}

async fn collect(
    src: &CloudWatchSource,
    r: QueryRequest,
) -> (
    Vec<stratadb_evidence_sources::EvidenceEvent>,
    stratadb_evidence_sources::QueryOutcome,
) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(2); // small: exercises backpressure
    let consumer = tokio::spawn(async move {
        let mut all = Vec::new();
        while let Some(b) = rx.recv().await {
            all.extend(b);
        }
        all
    });
    let outcome = src
        .query(r, tx, CancellationToken::new())
        .await
        .expect("query");
    (consumer.await.expect("join"), outcome)
}

#[tokio::test]
async fn paginates_and_parses_events() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .and(body_partial_json(json!({"nextToken": "t1"})))
        .respond_with(ok(json!({"events": [
            ev("3", 3000, "web-1", r#"{"level":"error","message":"payment failed","request_id":"req-12345678","order_id":7}"#),
        ], "nextToken": "t2"})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .and(body_partial_json(json!({"nextToken": "t2"})))
        .respond_with(ok(json!({"events": [
            ev("4", 4000, "web-1", "[ERROR]\t2024-05-01T10:00:00.123Z\t8f5a1b2c-0000-4000-8000-123456789abc\tKeyError: 'x'"),
        ]})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(json!({"events": [
            ev("1", 1000, "web-1", "INFO started in 35ms"),
            ev("2", 2000, "web-2", "WARNING disk at 91%"),
        ], "nextToken": "t1"})))
        .with_priority(5)
        .mount(&server)
        .await;

    let src = CloudWatchSource::new("mock", api(&server).await);
    let (events, outcome) = collect(&src, req(&["/app/web"], 1000)).await;
    assert_eq!(outcome.completeness, Completeness::Complete);
    assert_eq!(outcome.stats.pages, 3);
    assert_eq!(events.len(), 4);
    let e3 = events.iter().find(|e| e.event_id == "3").expect("event 3");
    assert_eq!(e3.level, Some(Level::Error));
    assert_eq!(e3.message, "payment failed");
    assert!(e3.ids.iter().any(|i| i.value == "req-12345678"));
    let e4 = events.iter().find(|e| e.event_id == "4").expect("event 4");
    assert!(
        e4.ids
            .iter()
            .any(|i| i.value == "8f5a1b2c-0000-4000-8000-123456789abc")
    );
    assert_eq!(
        events
            .iter()
            .find(|e| e.event_id == "2")
            .and_then(|e| e.level),
        Some(Level::Warn)
    );
}

#[tokio::test]
async fn retries_through_throttling() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ResponseTemplate::new(400).set_body_raw(
            r#"{"__type":"ThrottlingException","message":"Rate exceeded"}"#,
            JSON,
        ))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(json!({"events": [ev("1", 1, "s", "ERROR boom")]})))
        .with_priority(5)
        .mount(&server)
        .await;
    let src = CloudWatchSource::new("mock", api(&server).await);
    let (events, outcome) = collect(&src, req(&["/g"], 10)).await;
    assert_eq!(events.len(), 1);
    assert_eq!(outcome.completeness, Completeness::Complete);
    let received = server.received_requests().await.unwrap_or_default();
    assert_eq!(received.len(), 3, "2 throttled attempts + 1 success");
}

#[tokio::test]
async fn persistent_throttling_is_reported_not_hidden() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ResponseTemplate::new(400).set_body_raw(
            r#"{"__type":"ThrottlingException","message":"Rate exceeded"}"#,
            JSON,
        ))
        .mount(&server)
        .await;
    let src = CloudWatchSource::new("mock", api(&server).await);
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let err = src
        .query(req(&["/g"], 10), tx, CancellationToken::new())
        .await
        .expect_err("must fail");
    assert!(err.to_string().contains("throttled"), "{err}");
}

#[tokio::test]
async fn max_events_truncates_and_says_so() {
    let server = MockServer::start().await;
    let events: Vec<_> = (0..50)
        .map(|i| ev(&i.to_string(), i, "s", "INFO x"))
        .collect();
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(json!({"events": events, "nextToken": "more"})))
        .mount(&server)
        .await;
    let src = CloudWatchSource::new("mock", api(&server).await);
    let (got, outcome) = collect(&src, req(&["/g"], 20)).await;
    assert_eq!(got.len(), 20);
    assert_eq!(
        outcome.completeness,
        Completeness::Truncated {
            limit: "max events (older events not fetched)".into()
        }
    );
}

#[tokio::test]
async fn source_side_level_filter_keeps_unlevelled_lines() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(json!({"events": [ev("1", 1, "s", "INFO a"), ev("2", 2, "s", "ERROR b"), ev("3", 3, "s", "  File \"x.py\", line 1, in f"), ev("4", 4, "s", "CRITICAL c")]})))
        .mount(&server)
        .await;
    let src = CloudWatchSource::new("mock", api(&server).await);
    let mut r = req(&["/g"], 10);
    r.filter.min_level = Some(Level::Error);
    let (got, outcome) = collect(&src, r).await;
    // INFO dropped; the unlevelled frame line is kept for joining (strict filter runs after joining)
    assert_eq!(
        got.iter().map(|e| e.event_id.as_str()).collect::<Vec<_>>(),
        vec!["2", "3", "4"]
    );
    assert_eq!(outcome.stats.events_received, 4);
}

#[tokio::test]
async fn validate_and_list_groups() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("Action=GetCallerIdentity"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"<GetCallerIdentityResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/"><GetCallerIdentityResult><Arn>arn:aws:iam::123456789012:user/reader</Arn><UserId>AIDATEST</UserId><Account>123456789012</Account></GetCallerIdentityResult><ResponseMetadata><RequestId>r</RequestId></ResponseMetadata></GetCallerIdentityResponse>"#,
            "text/xml",
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("DescribeLogGroups"))
        .and(body_partial_json(json!({"nextToken": "p2"})))
        .respond_with(ok(json!({"logGroups": [{"logGroupName": "/app/worker", "storedBytes": 2000, "retentionInDays": 30, "creationTime": 1}]})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("DescribeLogGroups"))
        .respond_with(ok(json!({"logGroups": [{"logGroupName": "/app/web", "storedBytes": 1000, "retentionInDays": 14, "creationTime": 1}], "nextToken": "p2"})))
        .with_priority(5)
        .mount(&server)
        .await;
    let a = api(&server).await;
    let v = discover::validate(&a).await;
    assert_eq!(
        v.identity.as_ref().map(|i| i.account.as_str()),
        Some("123456789012")
    );
    assert!(v.can_list_log_groups, "{:?}", v.list_error);
    let (groups, truncated) = discover::list_log_groups(&a, None, 100)
        .await
        .expect("list");
    assert!(!truncated);
    assert_eq!(
        groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
        vec!["/app/web", "/app/worker"]
    );
    assert_eq!(groups[0].retention_days, Some(14));
}

#[tokio::test]
async fn access_denied_is_explained() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("DescribeLogGroups"))
        .respond_with(ResponseTemplate::new(400).set_body_raw(
            r#"{"__type":"AccessDeniedException","message":"User is not authorized to perform: logs:DescribeLogGroups"}"#,
            JSON,
        ))
        .mount(&server)
        .await;
    let a = api(&server).await;
    let err = discover::list_log_groups(&a, None, 10)
        .await
        .expect_err("denied");
    assert!(err.to_string().contains("access denied"), "{err}");
}

#[tokio::test]
async fn insights_polls_until_complete() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("StartQuery"))
        .respond_with(ok(json!({"queryId": "q-1"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("GetQueryResults"))
        .respond_with(ok(json!({"status": "Running", "results": []})))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("GetQueryResults"))
        .respond_with(ok(json!({
            "status": "Complete",
            "results": [[{"field": "@timestamp", "value": "2024-05-01 10:00:00.000"}, {"field": "@message", "value": "ERROR x"}, {"field": "@ptr", "value": "abc"}]],
            "statistics": {"recordsMatched": 1.0, "recordsScanned": 100.0, "bytesScanned": 2000000000.0}
        })))
        .with_priority(5)
        .mount(&server)
        .await;
    let a = api(&server).await;
    let req = insights::InsightsRequest {
        groups: vec!["/app/web".to_owned()],
        range: TimeRange {
            start_ms: 0,
            end_ms: 3_600_000,
        },
        query: "fields @timestamp, @message".into(),
        limit: 100,
        usd_per_gb: 0.005,
        poll_interval: Duration::from_millis(5),
        max_wait: Duration::from_secs(5),
    };
    let r = insights::run(&a, &req, CancellationToken::new())
        .await
        .expect("insights");
    assert_eq!(r.status, "Complete");
    assert_eq!(r.columns, vec!["@timestamp", "@message"]);
    assert_eq!(r.rows.len(), 1);
    assert!(
        (r.stats.usd_actual - 0.01).abs() < 1e-9,
        "2 GB at $0.005/GB"
    );
}

#[tokio::test]
async fn follow_deduplicates_overlapping_polls() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(
            json!({"events": [ev("a", 1000, "s", "INFO one"), ev("b", 2000, "s", "INFO two")]}),
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(ok(json!({"events": [ev("a", 1000, "s", "INFO one"), ev("late", 1500, "s", "INFO late"), ev("b", 2000, "s", "INFO two"), ev("c", 3000, "s", "INFO three")]})))
        .with_priority(5)
        .mount(&server)
        .await;
    let a = api(&server).await;
    let mut f = Follower::new("mock", vec!["/g".into()], None, 0, 60_000);
    let first = f.poll(&a, 5000).await.expect("poll 1");
    assert_eq!(first.events.len(), 2);
    let second = f.poll(&a, 6000).await.expect("poll 2");
    let ids: Vec<_> = second.events.iter().map(|e| e.event_id.as_str()).collect();
    assert_eq!(ids, vec!["late", "c"]);
    assert!(second.possible_gaps.is_empty());
}

#[tokio::test]
async fn pasted_keys_are_used_to_sign_requests() {
    let server = MockServer::start().await;
    // Only answers if the SigV4 Authorization header carries the pasted access key id.
    Mock::given(method("POST"))
        .and(target("DescribeLogGroups"))
        .and(header_regex(
            "authorization",
            "Credential=AKIAIOSFODNN7EXAMPLE/",
        ))
        .respond_with(ok(
            json!({"logGroups": [{"logGroupName": "/signed/with/pasted/keys"}]}),
        ))
        .mount(&server)
        .await;
    let pasted = "export AWS_ACCESS_KEY_ID=\"AKIAIOSFODNN7EXAMPLE\"\nexport AWS_SECRET_ACCESS_KEY=\"wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\"\nexport AWS_SESSION_TOKEN=\"\"";
    let (keys, _) = stratadb_source_cloudwatch::keys::parse(pasted).expect("parse");
    let cfg = CwSourceConfig {
        name: "keys".into(),
        profile: None,
        region: "us-east-1".into(),
        role_arn: None,
        credentials: stratadb_source_cloudwatch::config::CredentialMode::PastedKeys,
    };
    let opts = ClientOptions {
        max_attempts: 1,
        adaptive_retry: false,
        initial_backoff: Duration::from_millis(1),
        operation_timeout: Duration::from_secs(10),
        endpoint_url: Some(server.uri()),
        static_test_credentials: false,
    };
    let a = stratadb_source_cloudwatch::config::connect_with_keys(&cfg, &opts, Some(&keys))
        .await
        .expect("client");
    let (groups, _) = discover::list_log_groups(&a, None, 10)
        .await
        .expect("signed request accepted");
    assert_eq!(groups[0].name, "/signed/with/pasted/keys");
    // And a pasted-keys source without keys refuses to fall back to other credentials.
    assert!(
        stratadb_source_cloudwatch::config::connect_with_keys(&cfg, &opts, None)
            .await
            .is_err()
    );
}
