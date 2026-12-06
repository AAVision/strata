//! One place that turns a raw line into an [`EvidenceEvent`], so every adapter
//! parses, bounds and extracts ids the same way.

use crate::{EvidenceEvent, MAX_MESSAGE_BYTES, RawRef, TsProvenance, ids, parse};

/// Cut a string at a UTF-8 boundary at most `max` bytes long.
pub fn truncate_utf8(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_owned(), false);
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_owned(), true)
}

/// FNV-1a over byte slices: stable synthesized ids and line hashes.
pub fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in *p {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

#[derive(Debug)]
pub struct LineMeta<'a> {
    pub source_id: &'a str,
    pub event_id: String,
    pub stream: &'a str,
    pub group: &'a str,
    pub raw_ref: RawRef,
    /// Timestamp the source itself attaches (Loki, OTLP); `None` for files.
    pub source_ts_ms: Option<i64>,
    /// Used when neither the source nor the line has a timestamp.
    pub fallback_ts_ms: i64,
    pub ingestion_ms: Option<i64>,
}

/// Parse and normalize one line. Timestamp precedence: source timestamp, then a
/// field inside the line, then a timestamp prefix of a plain line, then the fallback
/// (recorded as `Inherited`).
pub fn event_from_line(raw: &str, m: LineMeta<'_>) -> EvidenceEvent {
    let (raw, truncated) = truncate_utf8(raw, MAX_MESSAGE_BYTES);
    let p = parse::parse_line(&raw);
    let ids = ids::extract(p.fields.as_ref(), &raw, p.format_request_id.as_deref());
    let (ts, prov) = if let Some(t) = m.source_ts_ms {
        (t, TsProvenance::SourceTimestamp)
    } else if let Some((t, name)) = &p.field_ts {
        (*t, TsProvenance::Field { name: name.clone() })
    } else if let Some(t) = parse::prefix_ts(&raw) {
        (t, TsProvenance::LinePrefix)
    } else {
        (m.fallback_ts_ms, TsProvenance::Inherited)
    };
    EvidenceEvent {
        source_id: m.source_id.to_owned(),
        event_id: m.event_id,
        timestamp_ms: ts,
        ts_provenance: prov,
        ingestion_ms: m.ingestion_ms,
        level: p.level,
        message: p.message,
        truncated,
        fields: p.fields,
        stream: m.stream.to_owned(),
        group: m.group.to_owned(),
        raw_ref: m.raw_ref,
        ids,
        joined: 1,
    }
}
