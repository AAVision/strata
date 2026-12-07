//! Built-in ID extraction: request, trace, span and task ids, plus `*_id`
//! entity fields. Users will add their own rules later (regex / JSON path).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::{ExtractedId, IdKind, IdProvenance};

/// At most this many ids are kept per event.
pub const MAX_IDS: usize = 16;

const REQUEST_KEYS: &[&str] = &[
    "request_id",
    "requestId",
    "requestid",
    "aws_request_id",
    "AWSRequestId",
    "x_request_id",
    "req_id",
    "correlation_id",
    "correlationId",
];
const TRACE_KEYS: &[&str] = &[
    "trace_id",
    "traceId",
    "traceid",
    "otelTraceID",
    "dd.trace_id",
    "xray_trace_id",
];
const SPAN_KEYS: &[&str] = &["span_id", "spanId", "otelSpanID", "dd.span_id"];
const TASK_KEYS: &[&str] = &["task_id", "taskId", "celery_task_id"];

static XRAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b1-[0-9a-f]{8}-[0-9a-f]{24}\b").expect("valid regex"));
static TRACEPARENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b00-([0-9a-f]{32})-([0-9a-f]{16})-[0-9a-f]{2}\b").expect("valid regex")
});
static REQUEST_ID_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:request[_ -]?id|x-request-id|req_id)[\s:=\x22']+([A-Za-z0-9][A-Za-z0-9._-]{7,63})").expect("valid regex")
});
/// `order_id=123`, `customer_id: "c-9"`, `orderItemId=5`, `"userID": 7`,
/// `account_uuid=…` in plain text (also inside JSON written into a message).
static ENTITY_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:^|[^A-Za-z0-9_])([A-Za-z][A-Za-z0-9_]{0,47}?(?:_id|_ID|_uuid|_UUID|Id|ID|Uuid|UUID))["']?\s*[=:]\s*["']?([A-Za-z0-9][A-Za-z0-9_-]{0,63})"#,
    )
    .expect("valid regex")
});

/// Entity names that are really request/trace plumbing, not tables.
const NOT_ENTITIES: &[&str] = &[
    "request",
    "req",
    "trace",
    "span",
    "task",
    "correlation",
    "x_request",
    "aws_request",
    "parent",
    "parent_span",
    "root",
    "message",
    "msg",
    "event",
    "log",
    "thread",
    "process",
];

const ID_SUFFIXES: &[&str] = &[
    "_id", "_ID", "-id", "_uuid", "_UUID", "Uuid", "UUID", "Id", "ID",
];

/// `orderItemId` → `order_item`, `customerID` → `customer`, `user_uuid` →
/// `user`, `Order-Id` → `order`. `None` when the key is not an entity id.
pub fn entity_from_key(key: &str) -> Option<String> {
    let stem = ID_SUFFIXES
        .iter()
        .find_map(|suf| key.strip_suffix(suf))
        .filter(|s| !s.is_empty())?;
    let e = snake(stem);
    (e.len() >= 2 && e.len() <= 48 && !NOT_ENTITIES.contains(&e.as_str())).then_some(e)
}

/// camelCase / PascalCase / kebab / dotted → snake_case, lowercase.
pub fn snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if c == '-' || c == '.' || c == ' ' || c == '_' {
            if !out.ends_with('_') && !out.is_empty() {
                out.push('_');
            }
            prev_lower = false;
        } else if c.is_ascii_uppercase() {
            if prev_lower && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    out.trim_matches('_').to_owned()
}
static CELERY_TASK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bTask [\w.]+\[([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\]")
        .expect("valid regex")
});

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() && s.len() <= 128 => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

struct Acc {
    out: Vec<ExtractedId>,
    seen: HashSet<(IdKind, String)>,
}

impl Acc {
    fn push(&mut self, kind: IdKind, value: String, source: &str, provenance: IdProvenance) {
        if self.out.len() >= MAX_IDS {
            return;
        }
        if self.seen.insert((kind.clone(), value.clone())) {
            self.out.push(ExtractedId {
                kind,
                value,
                source: source.to_owned(),
                provenance,
            });
        }
    }
}

fn scan_fields(acc: &mut Acc, m: &serde_json::Map<String, Value>) {
    for (k, v) in m {
        let Some(val) = scalar(v) else { continue };
        let kind = if REQUEST_KEYS.contains(&k.as_str()) {
            IdKind::Request
        } else if TRACE_KEYS.contains(&k.as_str()) {
            IdKind::Trace
        } else if SPAN_KEYS.contains(&k.as_str()) {
            IdKind::Span
        } else if TASK_KEYS.contains(&k.as_str()) {
            IdKind::Task
        } else if let Some(entity) = entity_from_key(k) {
            IdKind::Entity(entity)
        } else {
            continue;
        };
        acc.push(kind, val, k, IdProvenance::Field);
    }
}

/// Extract ids from structured fields (top level and one nested level) and from text.
pub fn extract(
    fields: Option<&Value>,
    text: &str,
    format_request_id: Option<&str>,
) -> Vec<ExtractedId> {
    let mut acc = Acc {
        out: Vec::new(),
        seen: HashSet::new(),
    };
    if let Some(r) = format_request_id {
        acc.push(
            IdKind::Request,
            r.to_owned(),
            "lambda",
            IdProvenance::Pattern,
        );
    }
    if let Some(Value::Object(map)) = fields {
        scan_fields(&mut acc, map);
        for (k, v) in map {
            if let Value::Object(inner) = v {
                scan_fields(&mut acc, inner);
                // `{"order": {"id": 42}}` → entity `order`.
                let entity = snake(k);
                if entity.len() >= 2
                    && entity.len() <= 48
                    && !NOT_ENTITIES.contains(&entity.as_str())
                {
                    for key in ["id", "uuid", "ID", "Id"] {
                        if let Some(val) = inner.get(key).and_then(scalar) {
                            acc.push(
                                IdKind::Entity(entity.clone()),
                                val,
                                &format!("{k}.{key}"),
                                IdProvenance::Field,
                            );
                            break;
                        }
                    }
                }
            }
        }
    }
    for m in XRAY.find_iter(text).take(4) {
        acc.push(
            IdKind::Trace,
            m.as_str().to_owned(),
            "x-ray",
            IdProvenance::Pattern,
        );
    }
    for c in TRACEPARENT.captures_iter(text).take(4) {
        acc.push(
            IdKind::Trace,
            c[1].to_owned(),
            "traceparent",
            IdProvenance::Pattern,
        );
        acc.push(
            IdKind::Span,
            c[2].to_owned(),
            "traceparent",
            IdProvenance::Pattern,
        );
    }
    for c in REQUEST_ID_TEXT.captures_iter(text).take(4) {
        acc.push(
            IdKind::Request,
            c[1].to_owned(),
            "request-id text",
            IdProvenance::Pattern,
        );
    }
    // Also for structured events: messages often carry `order_id=…` text.
    for c in ENTITY_KV.captures_iter(text).take(12) {
        let Some(entity) = entity_from_key(&c[1]) else {
            continue;
        };
        if REQUEST_KEYS.contains(&&c[1]) || TRACE_KEYS.contains(&&c[1]) {
            continue;
        }
        acc.push(
            IdKind::Entity(entity),
            c[2].to_owned(),
            &format!("{} text", &c[1]),
            IdProvenance::Pattern,
        );
    }
    for c in CELERY_TASK.captures_iter(text).take(4) {
        acc.push(
            IdKind::Task,
            c[1].to_owned(),
            "celery",
            IdProvenance::Pattern,
        );
    }
    acc.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_and_entities() {
        let f: Value = serde_json::from_str(
            r#"{"request_id":"abc12345","trace_id":"4bf92f3577b34da6a3ce929d0e0e4736","order_id":42,"ctx":{"user_id":"u-9"},"note":"x"}"#,
        )
        .expect("json");
        let ids = extract(Some(&f), "", None);
        let has = |k: IdKind, v: &str| ids.iter().any(|i| i.kind == k && i.value == v);
        assert!(has(IdKind::Request, "abc12345"));
        assert!(has(IdKind::Trace, "4bf92f3577b34da6a3ce929d0e0e4736"));
        assert!(has(IdKind::Entity("order".into()), "42"));
        assert!(has(IdKind::Entity("user".into()), "u-9"));
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn entity_key_values_in_text() {
        let ids = extract(
            None,
            "Task shop.tasks.charge[x] succeeded in 0.1s: None order_id=123 customer_id: \"c-9\" request_id=abcdefgh1",
            None,
        );
        let has = |k: IdKind, v: &str| ids.iter().any(|i| i.kind == k && i.value == v);
        assert!(has(IdKind::Entity("order".into()), "123"));
        assert!(has(IdKind::Entity("customer".into()), "c-9"));
        assert!(
            !ids.iter()
                .any(|i| i.kind == IdKind::Entity("request".into()))
        );
    }

    #[test]
    fn real_world_key_styles() {
        for (k, want) in [
            ("order_id", Some("order")),
            ("orderId", Some("order")),
            ("orderItemId", Some("order_item")),
            ("customerID", Some("customer")),
            ("CustomerId", Some("customer")),
            ("user_uuid", Some("user")),
            ("accountUUID", Some("account")),
            ("Order-Id", Some("order")),
            ("request_id", None),
            ("parentSpanId", None),
            ("id", None),
            ("valid", None),
            ("pid", None),
            ("xId", None),
        ] {
            assert_eq!(entity_from_key(k).as_deref(), want, "{k}");
        }
        let f: Value = serde_json::from_str(
            r#"{"msg":"charged","customerID":"c-1","orderItemId":9,"invoice":{"id":"0f8fad5b-d9cb-469f-a165-70867728950e","total":3},"ctx":{"accountUuid":"a-2"}}"#,
        )
        .expect("json");
        let ids = extract(
            Some(&f),
            "payment failed for paymentId=771234 user_id: 55",
            None,
        );
        let has = |e: &str, v: &str| {
            ids.iter()
                .any(|i| i.kind == IdKind::Entity(e.into()) && i.value == v)
        };
        assert!(has("customer", "c-1"));
        assert!(has("order_item", "9"));
        assert!(has("invoice", "0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(has("account", "a-2"));
        assert!(has("payment", "771234"));
        assert!(has("user", "55"));
        let ids = extract(
            None,
            r#"{"orderId": 4521, "requestId": "abcdefgh12"} x_order_id=7"#,
            None,
        );
        let has = |e: &str, v: &str| {
            ids.iter()
                .any(|i| i.kind == IdKind::Entity(e.into()) && i.value == v)
        };
        assert!(has("order", "4521"));
        assert!(has("x_order", "7"));
        assert!(
            !ids.iter()
                .any(|i| i.kind == IdKind::Entity("request".into()))
        );
    }

    #[test]
    fn text_patterns() {
        let t = "GET /x traceparent=00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01 \
                 Root=1-5759e988-bd862e3fe1be46a994272793 request_id=req-7f3a9c1d \
                 Task shop.tasks.charge[0f8fad5b-d9cb-469f-a165-70867728950e] raised unexpected";
        let ids = extract(None, t, None);
        let kinds: Vec<_> = ids.iter().map(|i| (&i.kind, i.value.as_str())).collect();
        assert!(kinds.contains(&(&IdKind::Trace, "4bf92f3577b34da6a3ce929d0e0e4736")));
        assert!(kinds.contains(&(&IdKind::Span, "00f067aa0ba902b7")));
        assert!(kinds.contains(&(&IdKind::Trace, "1-5759e988-bd862e3fe1be46a994272793")));
        assert!(kinds.contains(&(&IdKind::Request, "req-7f3a9c1d")));
        assert!(kinds.contains(&(&IdKind::Task, "0f8fad5b-d9cb-469f-a165-70867728950e")));
    }

    #[test]
    fn bounded_and_deduplicated() {
        let mut obj = serde_json::Map::new();
        for i in 0..50 {
            obj.insert(format!("thing{i}_id"), Value::from(i));
        }
        let ids = extract(
            Some(&Value::Object(obj)),
            "request_id=abcdefgh request_id=abcdefgh",
            None,
        );
        assert_eq!(ids.len(), MAX_IDS);
    }
}
