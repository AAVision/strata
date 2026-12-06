//! `stratadb-cw-mock`: serve the synthetic logs as a fake CloudWatch Logs + STS endpoint
//! on 127.0.0.1 only. Point StrataDB at it with STRATADB_CW_ENDPOINT=http://127.0.0.1:4599.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)]

use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use serde_json::{Value, json};
use stratadb_cw_mock::{GROUPS, events_between, matches_pattern};
use wiremock::matchers::{body_string_contains, header, method};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Debug, Parser)]
#[command(
    name = "stratadb-cw-mock",
    about = "Fake CloudWatch Logs endpoint with synthetic logs (local testing only)"
)]
struct Args {
    #[arg(long, default_value_t = 4599)]
    port: u16,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn json_resp(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(v.to_string(), "application/x-amz-json-1.1")
}

fn body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

const RETENTION: [u32; 3] = [14, 30, 7];

struct Groups {
    anchor_s: i64,
}
impl Respond for Groups {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let b = body(req);
        let pat = b
            .get("logGroupNamePattern")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let groups: Vec<Value> = GROUPS
            .iter()
            .enumerate()
            .filter(|(_, g)| g.to_lowercase().contains(&pat))
            .map(|(i, g)| {
                json!({"logGroupName": g, "arn": format!("arn:aws:logs:us-east-1:000000000000:log-group:{g}:*"),
                       "storedBytes": 2_000_000_000u64 * (i as u64 + 1), "retentionInDays": RETENTION[i],
                       "creationTime": (self.anchor_s - 90 * 86_400) * 1000, "logGroupClass": "STANDARD"})
            })
            .collect();
        json_resp(json!({"logGroups": groups}))
    }
}

struct Filter {
    anchor_s: i64,
}
impl Respond for Filter {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let b = body(req);
        let group = b
            .get("logGroupIdentifier")
            .or_else(|| b.get("logGroupName"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let start = b.get("startTime").and_then(Value::as_i64).unwrap_or(0);
        let end = b.get("endTime").and_then(Value::as_i64).unwrap_or(i64::MAX);
        let limit = b
            .get("limit")
            .and_then(Value::as_i64)
            .unwrap_or(1000)
            .clamp(1, 10_000) as usize;
        let offset: usize = b
            .get("nextToken")
            .and_then(Value::as_str)
            .and_then(|t| t.strip_prefix("o:"))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let pattern = b.get("filterPattern").and_then(Value::as_str).unwrap_or("");
        if !GROUPS.contains(&group) {
            return ResponseTemplate::new(400).set_body_raw(
                json!({"__type": "ResourceNotFoundException", "message": "The specified log group does not exist."}).to_string(),
                "application/x-amz-json-1.1",
            );
        }
        let all: Vec<_> = events_between(group, start, end, now_ms(), self.anchor_s)
            .into_iter()
            .filter(|e| matches_pattern(pattern, &e.message))
            .collect();
        let page: Vec<Value> = all
            .iter()
            .skip(offset)
            .take(limit)
            .map(|e| e.to_json())
            .collect();
        let mut out = json!({"events": page, "searchedLogStreams": []});
        if offset + limit < all.len() {
            out["nextToken"] = Value::from(format!("o:{}", offset + limit));
        }
        json_resp(out)
    }
}

struct Results {
    anchor_s: i64,
}
impl Respond for Results {
    fn respond(&self, _req: &Request) -> ResponseTemplate {
        // Simplified Insights: the latest 100 error-ish events across groups.
        let now = now_ms();
        let mut rows = Vec::new();
        for g in GROUPS {
            for e in events_between(g, now - 3_600_000, now, now, self.anchor_s)
                .into_iter()
                .rev()
                .filter(|e| e.message.contains("ERROR"))
                .take(34)
            {
                rows.push(json!([
                    {"field": "@timestamp", "value": e.ts.to_string()},
                    {"field": "@logStream", "value": e.stream},
                    {"field": "@message", "value": e.message},
                    {"field": "@ptr", "value": "x"}
                ]));
            }
        }
        json_resp(json!({"status": "Complete", "results": rows,
            "statistics": {"recordsMatched": rows.len() as f64, "recordsScanned": 120000.0, "bytesScanned": 350000000.0}}))
    }
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let listener = match std::net::TcpListener::bind(("127.0.0.1", args.port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot bind 127.0.0.1:{}: {e}", args.port);
            std::process::exit(1);
        }
    };
    let server = MockServer::builder().listener(listener).start().await;
    let anchor_s = now_ms() / 1000;
    let target = |op: &str| header("x-amz-target", format!("Logs_20140328.{op}").as_str());
    Mock::given(method("POST"))
        .and(body_string_contains("Action=GetCallerIdentity"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "<GetCallerIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\"><GetCallerIdentityResult><Arn>arn:aws:iam::000000000000:user/stratadb-mock</Arn><UserId>AIDAMOCK</UserId><Account>000000000000</Account></GetCallerIdentityResult><ResponseMetadata><RequestId>mock</RequestId></ResponseMetadata></GetCallerIdentityResponse>",
            "text/xml",
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("DescribeLogGroups"))
        .respond_with(Groups { anchor_s })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("FilterLogEvents"))
        .respond_with(Filter { anchor_s })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("StartQuery"))
        .respond_with(json_resp(json!({"queryId": "mock-query"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("GetQueryResults"))
        .respond_with(Results { anchor_s })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(target("StopQuery"))
        .respond_with(json_resp(json!({"success": true})))
        .mount(&server)
        .await;
    println!(
        "stratadb-cw-mock listening on {} (synthetic data, local only)",
        server.uri()
    );
    println!("database-outage burst: 3h ago, 20 minutes long. Ctrl-C to stop.");
    let _ = tokio::signal::ctrl_c().await;
}
