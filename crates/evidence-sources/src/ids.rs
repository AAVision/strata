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
/// `order_id=123`, `customer_id: "c-9"` in plain text.
static ENTITY_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b([a-z][a-z0-9]{1,30})_id\s*[=:]\s*"?([A-Za-z0-9][A-Za-z0-9_-]{0,63})"#)
        .expect("valid regex")
});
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
        let mut scan = |m: &serde_json::Map<String, Value>| {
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
                } else if let Some(entity) = k.strip_suffix("_id").or_else(|| k.strip_suffix("Id"))
                {
                    if entity.is_empty() || entity.len() > 48 {
                        continue;
                    }
                    IdKind::Entity(entity.to_ascii_lowercase())
                } else {
                    continue;
                };
                acc.push(kind, val, k, IdProvenance::Field);
            }
        };
        scan(map);
        for v in map.values() {
            if let Value::Object(inner) = v {
                scan(inner);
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
    if fields.is_none() {
        for c in ENTITY_KV.captures_iter(text).take(8) {
            let entity = c[1].to_ascii_lowercase();
            if matches!(
                entity.as_str(),
                "request" | "req" | "trace" | "span" | "task"
            ) {
                continue;
            }
            acc.push(
                IdKind::Entity(entity.clone()),
                c[2].to_owned(),
                &format!("{entity}_id text"),
                IdProvenance::Pattern,
            );
        }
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
