//! Deterministic synthetic CloudWatch logs. Every event is a pure function of
//! (group, second), so history and "live" events (for follow mode) come from
//! the same generator and nothing is stored. Synthetic data only.
#![forbid(unsafe_code)]

use serde_json::{Value, json};

pub const GROUPS: [&str; 3] = [
    "/ecs/shop-web",
    "/ecs/shop-worker",
    "/aws/lambda/shop-payments",
];

fn mix(a: u64, b: u64) -> u64 {
    let mut z = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn uuid(h: u64) -> String {
    let h2 = mix(h, 7);
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (h >> 32) as u32,
        (h >> 16) as u16,
        h & 0xfff,
        h2 & 0xfff,
        h2 >> 16 & 0xffff_ffff_ffff
    )
}

fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil from days (H. Hinnant)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms.rem_euclid(1000)
    )
}

/// One synthetic event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub ts: i64,
    pub ingest: i64,
    pub stream: String,
    pub message: String,
}

impl Event {
    pub fn to_json(&self) -> Value {
        json!({"eventId": self.id, "timestamp": self.ts, "ingestionTime": self.ingest, "logStreamName": self.stream, "message": self.message})
    }
}

/// A database outage: the web service logs connection errors in this window
/// (relative to `anchor_s`), and the worker times out.
pub fn outage(anchor_s: i64) -> (i64, i64) {
    (anchor_s - 3 * 3600, anchor_s - 3 * 3600 + 20 * 60)
}

const TB_KEYERROR: &str = "Traceback (most recent call last):\n  File \"/usr/local/lib/python3.12/site-packages/django/core/handlers/base.py\", line 197, in _get_response\n    response = wrapped_callback(request, *callback_args, **callback_kwargs)\n  File \"/app/payments/views.py\", line 41, in charge\n    amount = order.metadata[\"amount\"]\nKeyError: 'amount'";
const TB_DB: &str = "Traceback (most recent call last):\n  File \"/usr/local/lib/python3.12/site-packages/django/db/backends/base/base.py\", line 275, in ensure_connection\n    self.connect()\n  File \"/app/shop/orders/services.py\", line 88, in load_order\n    return Order.objects.get(pk=order_id)\npsycopg2.OperationalError: could not connect to server: Connection refused";

/// Events of one group for one second.
pub fn events_at(group_idx: usize, sec: i64, anchor_s: i64) -> Vec<Event> {
    let h = mix(group_idx as u64 + 1, sec as u64);
    let p = h % 1000;
    let base_ms = sec * 1000 + (h % 1000) as i64 % 997;
    let late = if h.is_multiple_of(97) {
        7 * 60_000
    } else {
        200
    };
    let stream_n = h % 3;
    let mut out = Vec::new();
    let mut push = |off: i64, stream: String, message: String| {
        let ts = base_ms + off;
        out.push(Event {
            id: format!("{}-{}-{}", group_idx, sec, off),
            ts,
            ingest: ts + late,
            stream,
            message,
        });
    };
    let req = uuid(h);
    let order = 1 + (h >> 20) % 40_000;
    let (o_start, o_end) = outage(anchor_s);
    let in_outage = sec >= o_start && sec < o_end;
    match group_idx {
        0 => {
            let stream = format!("web/shop-web/{:08x}", 0xa1b2_c300 + stream_n);
            if in_outage && p < 300 {
                push(0, stream, json!({"level": "ERROR", "logger": "django.request", "message": "Internal Server Error: /api/orders", "request_id": req, "order_id": order, "exc_info": TB_DB}).to_string());
            } else if p < 4 {
                push(0, stream, json!({"level": "ERROR", "logger": "django.request", "message": "Internal Server Error: /api/payments/charge", "request_id": req, "order_id": order, "exc_info": TB_KEYERROR}).to_string());
            } else if p < 12 {
                push(0, stream, json!({"level": "WARNING", "logger": "shop.http", "message": format!("slow request GET /api/orders/{order} took {}ms", 1200 + h % 3000), "request_id": req, "order_id": order}).to_string());
            } else if p < 250 {
                let path = [
                    "/api/orders",
                    "/api/cart",
                    "/api/payments/charge",
                    "/health",
                ][(h >> 8) as usize % 4];
                push(0, stream, json!({"level": "INFO", "logger": "shop.http", "message": format!("{path} 200 in {}ms", 5 + h % 180), "request_id": req, "order_id": order, "status": 200}).to_string());
            }
        }
        1 => {
            let stream = format!("worker/shop-worker/{:08x}", 0xc0ff_ee00 + stream_n);
            let t = iso(base_ms);
            if in_outage && p < 120 {
                push(
                    0,
                    stream,
                    format!(
                        "{t} ERROR celery.app.trace: Task shop.tasks.sync_inventory[{req}] raised unexpected: OperationalError('could not connect to server: Connection refused')"
                    ),
                );
            } else if p < 3 {
                // A traceback split into separate log events (exercises multi-line joining).
                push(
                    0,
                    stream.clone(),
                    format!(
                        "{t} ERROR celery.app.trace: Task shop.tasks.send_receipt[{req}] raised unexpected: KeyError('email')"
                    ),
                );
                push(
                    1,
                    stream.clone(),
                    "Traceback (most recent call last):".into(),
                );
                push(
                    2,
                    stream.clone(),
                    "  File \"/app/shop/tasks.py\", line 132, in send_receipt".into(),
                );
                push(3, stream.clone(), "    to = customer[\"email\"]".into());
                push(4, stream, "KeyError: 'email'".into());
            } else if p < 9 {
                push(
                    0,
                    stream,
                    format!(
                        "{t} WARNING celery.worker: Task shop.tasks.charge[{req}] retry: Retry in 30s: TimeoutError('gateway did not answer')"
                    ),
                );
            } else if p < 150 {
                push(
                    0,
                    stream,
                    format!(
                        "{t} INFO celery.app.trace: Task shop.tasks.charge[{req}] succeeded in {}.{:03}s: None order_id={order}",
                        h % 2,
                        h % 1000
                    ),
                );
            }
        }
        _ => {
            let stream = format!(
                "{}/[$LATEST]{:032x}",
                iso(sec * 1000)
                    .get(..10)
                    .unwrap_or("2026-01-01")
                    .replace('-', "/"),
                mix(h, 3) as u128
            );
            if p < 100 {
                push(
                    0,
                    stream.clone(),
                    format!("START RequestId: {req} Version: $LATEST"),
                );
                push(
                    5,
                    stream.clone(),
                    format!(
                        "[INFO]\t{}\t{req}\tcharging order {order}",
                        iso(base_ms + 5)
                    ),
                );
                if p < 5 {
                    push(
                        9,
                        stream.clone(),
                        format!("[ERROR]\t{}\t{req}\tKeyError: 'currency'", iso(base_ms + 9)),
                    );
                } else if p < 7 {
                    push(
                        9,
                        stream.clone(),
                        format!(
                            "{} {req} Task timed out after 30.03 seconds",
                            iso(base_ms + 9)
                        ),
                    );
                }
                push(12, stream.clone(), format!("END RequestId: {req}"));
                push(
                    13,
                    stream,
                    format!(
                        "REPORT RequestId: {req}\tDuration: {}.12 ms\tBilled Duration: {} ms\tMemory Size: 512 MB\tMax Memory Used: {} MB",
                        20 + h % 900,
                        21 + h % 900,
                        80 + h % 100
                    ),
                );
            }
        }
    }
    out
}

/// All events of a group in [start_ms, end_ms), oldest first. History is capped at 7 days.
pub fn events_between(
    group: &str,
    start_ms: i64,
    end_ms: i64,
    now_ms: i64,
    anchor_s: i64,
) -> Vec<Event> {
    let Some(gi) = GROUPS.iter().position(|g| *g == group) else {
        return vec![];
    };
    let end_ms = end_ms.min(now_ms);
    let start_ms = start_ms.max(now_ms - 7 * 86_400_000);
    let mut out = Vec::new();
    let mut sec = start_ms.div_euclid(1000) - 1;
    while sec * 1000 < end_ms {
        for e in events_at(gi, sec, anchor_s) {
            if e.ts >= start_ms && e.ts < end_ms {
                out.push(e);
            }
        }
        sec += 1;
    }
    out
}

/// CloudWatch filter patterns, simplified: `?a ?b` (any of), plain terms (all of),
/// quoted phrases. JSON (`{ ... }`) patterns are accepted but not evaluated by the mock.
pub fn matches_pattern(pattern: &str, message: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p.starts_with('{') {
        return true;
    }
    let mut any: Vec<String> = Vec::new();
    let mut all: Vec<String> = Vec::new();
    let mut rest = p;
    while !rest.is_empty() {
        rest = rest.trim_start();
        let optional = rest.starts_with('?');
        if optional {
            rest = &rest[1..];
        }
        let term: String;
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            term = r[..end].to_owned();
            rest = r.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            term = rest[..end].to_owned();
            rest = &rest[end..];
        }
        if term.is_empty() {
            continue;
        }
        if optional {
            any.push(term)
        } else {
            all.push(term)
        }
    }
    all.iter().all(|t| message.contains(t.as_str()))
        && (any.is_empty() || any.iter().any(|t| message.contains(t.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_ordered() {
        let a = events_between("/ecs/shop-web", 0, 600_000, 1_000_000, 0);
        let b = events_between("/ecs/shop-web", 0, 600_000, 1_000_000, 0);
        assert_eq!(a, b);
        assert!(!a.is_empty());
        assert!(a.iter().all(|e| e.ts >= 0 && e.ts < 600_000));
    }

    #[test]
    fn outage_produces_db_errors() {
        let anchor = 100_000;
        let (s, e) = outage(anchor);
        let ev = events_between("/ecs/shop-web", s * 1000, e * 1000, anchor * 1000, anchor);
        assert!(
            ev.iter()
                .filter(|e| e.message.contains("OperationalError"))
                .count()
                > 100
        );
    }

    #[test]
    fn patterns() {
        assert!(matches_pattern("?ERROR ?Exception", "x ERROR y"));
        assert!(!matches_pattern("?ERROR ?Exception", "x INFO y"));
        assert!(matches_pattern("Task charge", "Task shop.tasks.charge"));
        assert!(!matches_pattern("Task missing", "Task shop.tasks.charge"));
        assert!(matches_pattern("\"timed out\"", "Task timed out after"));
        assert!(matches_pattern("{ $.level = \"ERROR\" }", "anything"));
    }

    #[test]
    fn iso_format() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_714_557_600_250), "2024-05-01T10:00:00.250Z");
    }
}
