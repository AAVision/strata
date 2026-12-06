//! Join multi-line records (stack traces) that a log shipper split into
//! separate events. Works per stream, in timestamp order, with hard bounds.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::{EvidenceEvent, MAX_MESSAGE_BYTES};

/// Max physical lines merged into one record.
pub const MAX_JOINED_LINES: u32 = 2000;
/// Max gap between a record and its continuation, in ms.
pub const MAX_GAP_MS: i64 = 2000;
/// Streams tracked at once (oldest forgotten beyond this).
const MAX_OPEN_STREAMS: usize = 4096;

static EXC_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z_][\w.]*(Error|Exception|Exit|Interrupt|Warning|Timeout|Exceeded)\b(:|$)")
        .expect("valid regex")
});

/// Does `next` continue `prev` (same stream, close in time)?
pub fn is_continuation(prev: &str, next: &str) -> bool {
    is_continuation_with_level(prev, None, next)
}

/// Like [`is_continuation`], also joining a traceback onto the ERROR line that
/// introduced it (`logger.exception(...)` split into separate events by a shipper).
pub fn is_continuation_with_level(
    prev: &str,
    prev_level: Option<crate::Level>,
    next: &str,
) -> bool {
    if next.starts_with("Traceback (most recent call last)")
        && prev_level.is_some_and(crate::Level::is_error)
        && !prev.contains("Traceback (most recent call last)")
    {
        return true;
    }
    if next.is_empty() {
        return false;
    }
    let first = next.chars().next().unwrap_or('x');
    if first == ' ' || first == '\t' {
        return true;
    }
    let starts = |p: &str| next.starts_with(p);
    if starts("During handling of the above exception")
        || starts("The above exception was the direct cause")
        || starts("Caused by:")
        || starts("Traceback (most recent call last)") && prev.contains("During handling")
    {
        return true;
    }
    // The final "SomeError: message" line of a Python traceback.
    let prev_last = prev.lines().last().unwrap_or("");
    prev.contains("Traceback (most recent call last)")
        && (prev_last.starts_with(' ') || prev_last.starts_with('\t'))
        && EXC_LINE.is_match(next)
}

/// Merge continuation events into their head event. Input must be sorted by timestamp.
pub fn join_continuations(events: Vec<EvidenceEvent>) -> Vec<EvidenceEvent> {
    let mut out: Vec<EvidenceEvent> = Vec::with_capacity(events.len());
    let mut open: HashMap<String, usize> = HashMap::new();
    for ev in events {
        if let Some(&idx) = open.get(&ev.stream) {
            let head = &mut out[idx];
            let within =
                ev.timestamp_ms - head.timestamp_ms <= MAX_GAP_MS && ev.group == head.group;
            if within
                && head.joined < MAX_JOINED_LINES
                && head.message.len() + ev.message.len() < MAX_MESSAGE_BYTES
                && is_continuation_with_level(&head.message, head.level, &ev.message)
            {
                head.message.push('\n');
                head.message.push_str(&ev.message);
                head.joined += 1;
                head.level = head.level.max(ev.level);
                for id in ev.ids {
                    if !head.ids.contains(&id) && head.ids.len() < crate::ids::MAX_IDS {
                        head.ids.push(id);
                    }
                }
                continue;
            }
        }
        if open.len() >= MAX_OPEN_STREAMS && !open.contains_key(&ev.stream) {
            open.clear(); // bounded: forget all open heads rather than grow
        }
        open.insert(ev.stream.clone(), out.len());
        out.push(ev);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Level, RawRef, TsProvenance};

    fn ev(stream: &str, ts: i64, msg: &str) -> EvidenceEvent {
        EvidenceEvent {
            source_id: "s".into(),
            event_id: format!("{stream}-{ts}"),
            timestamp_ms: ts,
            ts_provenance: TsProvenance::SourceTimestamp,
            ingestion_ms: None,
            level: crate::parse::parse_line(msg).level,
            message: msg.into(),
            truncated: false,
            fields: None,
            stream: stream.into(),
            group: "g".into(),
            raw_ref: RawRef::File {
                path: "x".into(),
                byte_offset: 0,
                byte_len: 0,
            },
            ids: vec![],
            joined: 1,
        }
    }

    #[test]
    fn joins_split_python_traceback_per_stream() {
        let events = vec![
            ev("a", 1000, "Traceback (most recent call last):"),
            ev("b", 1001, "INFO other stream"),
            ev("a", 1002, "  File \"app.py\", line 3, in handler"),
            ev("a", 1003, "    charge(order)"),
            ev("a", 1004, "KeyError: 'amount'"),
            ev("a", 1005, "INFO next request"),
        ];
        let out = join_continuations(events);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].joined, 4);
        assert!(out[0].message.ends_with("KeyError: 'amount'"));
        assert_eq!(out[0].level, Some(Level::Error));
        assert_eq!(out[2].message, "INFO next request");
    }

    #[test]
    fn traceback_joins_the_error_line_that_introduced_it() {
        let out = join_continuations(vec![
            ev(
                "w",
                0,
                "2026-01-01 ERROR celery.app.trace: Task x[0f8fad5b-d9cb-469f-a165-70867728950e] raised unexpected: KeyError('email')",
            ),
            ev("w", 1, "Traceback (most recent call last):"),
            ev(
                "w",
                2,
                "  File \"/app/shop/tasks.py\", line 132, in send_receipt",
            ),
            ev("w", 3, "KeyError: 'email'"),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].joined, 4);
        // but not onto an INFO line
        let out = join_continuations(vec![
            ev("w", 0, "INFO hello"),
            ev("w", 1, "Traceback (most recent call last):"),
        ]);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn does_not_join_across_large_gaps() {
        let out = join_continuations(vec![
            ev("a", 0, "Traceback (most recent call last):"),
            ev("a", 10_000, "  File \"x\""),
        ]);
        assert_eq!(out.len(), 2);
    }
}
