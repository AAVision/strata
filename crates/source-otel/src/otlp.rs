//! OTLP/JSON → evidence events. Handles `ExportLogsServiceRequest`
//! (`resourceLogs`) and `ExportTraceServiceRequest` (`resourceSpans`) as
//! written by the OpenTelemetry Collector's file exporter or sent to
//! `/v1/logs` and `/v1/traces`.

use serde_json::{Map, Value};
use strata_evidence_sources::build::{fnv, truncate_utf8};
use strata_evidence_sources::parse::bound_json;
use strata_evidence_sources::{
    EvidenceEvent, IdKind, IdProvenance, Level, MAX_MESSAGE_BYTES, RawRef, TsProvenance, ids,
};

/// OTLP `AnyValue` → JSON.
pub fn any_value(v: &Value) -> Value {
    let Some(o) = v.as_object() else {
        return Value::Null;
    };
    if let Some(s) = o.get("stringValue") {
        return s.clone();
    }
    if let Some(b) = o.get("boolValue") {
        return b.clone();
    }
    if let Some(i) = o.get("intValue") {
        // int64 is a string in OTLP/JSON.
        return i
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .map_or(i.clone(), Value::from);
    }
    if let Some(d) = o.get("doubleValue") {
        return d.clone();
    }
    if let Some(a) = o
        .get("arrayValue")
        .and_then(|a| a.get("values"))
        .and_then(Value::as_array)
    {
        return Value::Array(a.iter().take(256).map(any_value).collect());
    }
    if let Some(kv) = o
        .get("kvlistValue")
        .and_then(|a| a.get("values"))
        .and_then(Value::as_array)
    {
        return Value::Object(attrs(kv));
    }
    if let Some(b) = o.get("bytesValue") {
        return b.clone();
    }
    Value::Null
}

pub fn attrs(list: &[Value]) -> Map<String, Value> {
    let mut m = Map::new();
    for kv in list.iter().take(256) {
        if let (Some(k), Some(v)) = (kv.get("key").and_then(Value::as_str), kv.get("value")) {
            m.insert(k.to_owned(), any_value(v));
        }
    }
    m
}

fn nanos(v: Option<&Value>) -> Option<i128> {
    match v? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64().map(i128::from),
        _ => None,
    }
    .filter(|n| *n > 0)
}

fn severity(num: Option<i64>, text: Option<&str>) -> Option<Level> {
    if let Some(n) = num.filter(|n| *n > 0) {
        return Some(match n {
            1..=4 => Level::Trace,
            5..=8 => Level::Debug,
            9..=12 => Level::Info,
            13..=16 => Level::Warn,
            17..=20 => Level::Error,
            _ => Level::Fatal,
        });
    }
    text.and_then(Level::parse)
}

fn hex_id(v: Option<&Value>, len: usize) -> Option<String> {
    let s = v?.as_str()?.to_ascii_lowercase();
    (s.len() == len && s.chars().all(|c| c.is_ascii_hexdigit()) && s.chars().any(|c| c != '0'))
        .then_some(s)
}

fn service(resource: &Map<String, Value>) -> String {
    resource
        .get("service.name")
        .and_then(Value::as_str)
        .unwrap_or("unknown-service")
        .to_owned()
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counts {
    pub logs: usize,
    pub spans: usize,
    pub skipped: usize,
}

/// Convert one OTLP/JSON document. `origin` names the file or receiver; `doc_idx`
/// distinguishes documents inside one origin (NDJSON line number).
pub fn convert(
    doc: &Value,
    source_id: &str,
    origin: &str,
    doc_idx: u64,
    out: &mut Vec<EvidenceEvent>,
) -> Counts {
    let mut c = Counts::default();
    for (ri, rl) in doc
        .get("resourceLogs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let res = rl
            .get("resource")
            .and_then(|r| r.get("attributes"))
            .and_then(Value::as_array)
            .map(|a| attrs(a))
            .unwrap_or_default();
        let svc = service(&res);
        for (si, sl) in rl
            .get("scopeLogs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let scope = sl
                .get("scope")
                .and_then(|s| s.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            for (li, lr) in sl
                .get("logRecords")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let ts =
                    nanos(lr.get("timeUnixNano")).or_else(|| nanos(lr.get("observedTimeUnixNano")));
                let Some(ts) = ts else {
                    c.skipped += 1;
                    continue;
                };
                let body = lr.get("body").map(any_value).unwrap_or(Value::Null);
                let message = match &body {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                let (message, truncated) = truncate_utf8(&message, MAX_MESSAGE_BYTES);
                let mut fields = attrs(
                    lr.get("attributes")
                        .and_then(Value::as_array)
                        .map_or(&[][..], |v| v.as_slice()),
                );
                for (k, v) in &res {
                    fields.insert(format!("resource.{k}"), v.clone());
                }
                if !scope.is_empty() {
                    fields.insert("otel.scope".into(), Value::from(scope.clone()));
                }
                let trace = hex_id(lr.get("traceId"), 32);
                let span = hex_id(lr.get("spanId"), 16);
                let fv = bound_json(Value::Object(fields), 0);
                let mut idv = ids::extract(Some(&fv), &message, None);
                if let Some(t) = &trace {
                    idv.insert(
                        0,
                        strata_evidence_sources::ExtractedId {
                            kind: IdKind::Trace,
                            value: t.clone(),
                            source: "otlp.traceId".into(),
                            provenance: IdProvenance::Field,
                        },
                    );
                }
                if let Some(s) = &span {
                    idv.insert(
                        1.min(idv.len()),
                        strata_evidence_sources::ExtractedId {
                            kind: IdKind::Span,
                            value: s.clone(),
                            source: "otlp.spanId".into(),
                            provenance: IdProvenance::Field,
                        },
                    );
                }
                idv.truncate(ids::MAX_IDS);
                let event_id = format!(
                    "otlp-{:016x}-{doc_idx}-{ri}-{si}-{li}",
                    fnv(&[origin.as_bytes()])
                );
                out.push(EvidenceEvent {
                    source_id: source_id.to_owned(),
                    event_id,
                    timestamp_ms: (ts / 1_000_000) as i64,
                    ts_provenance: TsProvenance::SourceTimestamp,
                    ingestion_ms: nanos(lr.get("observedTimeUnixNano"))
                        .map(|n| (n / 1_000_000) as i64),
                    level: severity(
                        lr.get("severityNumber").and_then(Value::as_i64),
                        lr.get("severityText").and_then(Value::as_str),
                    ),
                    message,
                    truncated,
                    fields: Some(fv),
                    stream: svc.clone(),
                    group: "otel.logs".into(),
                    raw_ref: RawRef::Otlp {
                        origin: origin.to_owned(),
                        resource_idx: ri as u32,
                        scope_idx: si as u32,
                        record_idx: li as u32,
                    },
                    ids: idv,
                    joined: 1,
                });
                c.logs += 1;
            }
        }
    }
    for (ri, rs) in doc
        .get("resourceSpans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let res = rs
            .get("resource")
            .and_then(|r| r.get("attributes"))
            .and_then(Value::as_array)
            .map(|a| attrs(a))
            .unwrap_or_default();
        let svc = service(&res);
        for (si, ss) in rs
            .get("scopeSpans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            for (pi, sp) in ss
                .get("spans")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let (Some(start), end) = (
                    nanos(sp.get("startTimeUnixNano")),
                    nanos(sp.get("endTimeUnixNano")),
                ) else {
                    c.skipped += 1;
                    continue;
                };
                let name = sp.get("name").and_then(Value::as_str).unwrap_or("span");
                let dur_ms = end.map(|e| (e - start) as f64 / 1e6);
                let status = sp.get("status");
                let err = status.and_then(|s| s.get("code")).and_then(|c| {
                    c.as_i64()
                        .or_else(|| c.as_str().map(|t| if t.contains("ERROR") { 2 } else { 0 }))
                }) == Some(2);
                let status_msg = status
                    .and_then(|s| s.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let message = format!(
                    "span {name}{}{}",
                    dur_ms.map(|d| format!(" ({d:.1} ms)")).unwrap_or_default(),
                    if err {
                        format!(" ERROR {status_msg}")
                    } else {
                        String::new()
                    }
                );
                let mut fields = attrs(
                    sp.get("attributes")
                        .and_then(Value::as_array)
                        .map_or(&[][..], |v| v.as_slice()),
                );
                for (k, v) in &res {
                    fields.insert(format!("resource.{k}"), v.clone());
                }
                if let Some(p) = hex_id(sp.get("parentSpanId"), 16) {
                    fields.insert("otel.parent_span_id".into(), Value::from(p));
                }
                let fv = bound_json(Value::Object(fields), 0);
                let mut idv = ids::extract(Some(&fv), &message, None);
                if let Some(t) = hex_id(sp.get("traceId"), 32) {
                    idv.insert(
                        0,
                        strata_evidence_sources::ExtractedId {
                            kind: IdKind::Trace,
                            value: t,
                            source: "otlp.traceId".into(),
                            provenance: IdProvenance::Field,
                        },
                    );
                }
                if let Some(s) = hex_id(sp.get("spanId"), 16) {
                    idv.insert(
                        1.min(idv.len()),
                        strata_evidence_sources::ExtractedId {
                            kind: IdKind::Span,
                            value: s,
                            source: "otlp.spanId".into(),
                            provenance: IdProvenance::Field,
                        },
                    );
                }
                idv.truncate(ids::MAX_IDS);
                out.push(EvidenceEvent {
                    source_id: source_id.to_owned(),
                    event_id: format!(
                        "otlp-{:016x}-{doc_idx}-s{ri}-{si}-{pi}",
                        fnv(&[origin.as_bytes()])
                    ),
                    timestamp_ms: (start / 1_000_000) as i64,
                    ts_provenance: TsProvenance::SourceTimestamp,
                    ingestion_ms: None,
                    level: Some(if err { Level::Error } else { Level::Info }),
                    message,
                    truncated: false,
                    fields: Some(fv),
                    stream: svc.clone(),
                    group: "otel.spans".into(),
                    raw_ref: RawRef::Otlp {
                        origin: origin.to_owned(),
                        resource_idx: ri as u32,
                        scope_idx: si as u32,
                        record_idx: pi as u32,
                    },
                    ids: idv,
                    joined: 1,
                });
                c.spans += 1;
            }
        }
    }
    c
}
