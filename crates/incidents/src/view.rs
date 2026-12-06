//! A bounded, analyzed result set and the redacted views the UI pages through.
//! Raw messages stay in memory only; every view is redacted unless the user
//! explicitly reveals a single event.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use strata_evidence_sources::multiline::join_continuations;
use strata_evidence_sources::redact::{redact, redact_json};
use strata_evidence_sources::source::post_join_match;
use strata_evidence_sources::{CommonFilter, EvidenceEvent, ExtractedId, Level, RawRef};

use crate::{Analysis, Analyzer, Assignment};

/// Characters of a message shown in list rows.
pub const PREVIEW_CHARS: usize = 400;
/// Largest page the UI may request.
pub const MAX_PAGE: usize = 1000;

/// One row in the event list (redacted).
#[derive(Debug, Clone, Serialize)]
pub struct EventView {
    pub idx: usize,
    pub timestamp_ms: i64,
    pub level: Option<Level>,
    pub preview: String,
    pub multiline: bool,
    pub joined: u32,
    pub stream: String,
    pub group: String,
    pub ids: Vec<ExtractedId>,
    pub incident: Option<String>,
    pub pattern: Option<String>,
}

/// The full event (redacted unless `revealed`).
#[derive(Debug, Clone, Serialize)]
pub struct EventDetail {
    pub view: EventView,
    pub message: String,
    pub fields: Option<Value>,
    pub raw_ref: RawRef,
    pub ingestion_ms: Option<i64>,
    pub truncated: bool,
    pub revealed: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct PageFilter {
    pub incident: Option<String>,
    pub pattern: Option<String>,
    /// Show events carrying this id value (any id kind).
    pub id_value: Option<String>,
    pub min_level: Option<Level>,
    pub text: Option<String>,
    pub stream: Option<String>,
    /// Newest first (default) or oldest first.
    #[serde(default)]
    pub oldest_first: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub total_matching: usize,
    pub offset: usize,
    pub rows: Vec<EventView>,
}

#[derive(Debug)]
pub struct ResultSet {
    events: Vec<EvidenceEvent>,
    tags: Vec<Assignment>,
    analysis: Analysis,
    start_ms: i64,
    end_ms: i64,
}

fn preview(msg: &str) -> (String, bool) {
    let red = redact(msg);
    let multiline = red.contains('\n');
    let first: String = red.chars().take(PREVIEW_CHARS).collect();
    (first, multiline)
}

/// Range the histogram and sparklines cover. Normally the requested range;
/// for open-ended requests (starting at the epoch, as "all time" over files
/// does, or over 1,000× wider than the data) the data's own extent, so 20,000
/// events don't land in one bucket. Bounded ranges are never narrowed.
fn analysis_range(events: &[EvidenceEvent], start_ms: i64, end_ms: i64) -> (i64, i64) {
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return (start_ms, end_ms);
    };
    let lo = first.timestamp_ms.max(start_ms);
    let hi = last.timestamp_ms.saturating_add(1).min(end_ms).max(lo + 1);
    let data_span = (hi - lo).max(60_000);
    let requested = end_ms.saturating_sub(start_ms);
    if start_ms <= 0 || requested / 1000 > data_span {
        (lo, lo.saturating_add(data_span))
    } else {
        (start_ms, end_ms)
    }
}

impl ResultSet {
    /// Sort, join multi-line records, analyze. `max_events` keeps the newest events.
    pub fn build(
        events: Vec<EvidenceEvent>,
        start_ms: i64,
        end_ms: i64,
        max_events: usize,
    ) -> Self {
        Self::build_filtered(
            events,
            start_ms,
            end_ms,
            max_events,
            &CommonFilter::default(),
        )
    }

    /// Like [`ResultSet::build`], then applies the strict level/text filter
    /// *after* joining, so stack-trace frames stay attached to their error.
    pub fn build_filtered(
        mut events: Vec<EvidenceEvent>,
        start_ms: i64,
        end_ms: i64,
        max_events: usize,
        filter: &CommonFilter,
    ) -> Self {
        events.sort_by(|a, b| {
            a.timestamp_ms
                .cmp(&b.timestamp_ms)
                .then_with(|| a.event_id.cmp(&b.event_id))
        });
        events.dedup_by(|a, b| a.event_id == b.event_id && a.group == b.group);
        let mut events = join_continuations(events);
        events.retain(|e| post_join_match(filter, e));
        if events.len() > max_events {
            let drop = events.len() - max_events;
            events.drain(..drop);
        }
        let (a_start, a_end) = analysis_range(&events, start_ms, end_ms);
        let mut analyzer = Analyzer::new(a_start, a_end);
        let tags = events
            .iter()
            .enumerate()
            .map(|(i, e)| analyzer.add(i, e))
            .collect();
        Self {
            events,
            tags,
            analysis: analyzer.finish(),
            start_ms,
            end_ms,
        }
    }

    /// Append (follow mode) and re-analyze, keeping at most `max_events`.
    pub fn extend(self, more: Vec<EvidenceEvent>, end_ms: i64, max_events: usize) -> Self {
        let start = self.start_ms;
        let mut all = self.events;
        all.extend(more);
        Self::build(all, start, end_ms.max(self.end_ms), max_events)
    }

    /// All events (sorted, joined), for correlation. Messages are unredacted
    /// in memory; callers must redact before display.
    pub fn events(&self) -> &[EvidenceEvent] {
        &self.events
    }

    pub fn analysis(&self) -> &Analysis {
        &self.analysis
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn message_bytes(&self) -> usize {
        self.events.iter().map(|e| e.message.len()).sum()
    }

    fn view(&self, idx: usize) -> EventView {
        let e = &self.events[idx];
        let t = self.tags[idx];
        let (preview, multiline) = preview(&e.message);
        EventView {
            idx,
            timestamp_ms: e.timestamp_ms,
            level: e.level,
            preview,
            multiline,
            joined: e.joined,
            stream: e.stream.clone(),
            group: e.group.clone(),
            ids: e
                .ids
                .iter()
                .map(|i| ExtractedId {
                    value: redact(&i.value).into_owned(),
                    ..i.clone()
                })
                .collect(),
            incident: t.incident.map(|f| format!("{f:016x}")),
            pattern: t.pattern.map(|p| format!("{p:016x}")),
        }
    }

    fn matches(&self, idx: usize, f: &PageFilter) -> bool {
        let e = &self.events[idx];
        let t = self.tags[idx];
        if let Some(inc) = &f.incident
            && t.incident.map(|x| format!("{x:016x}")).as_deref() != Some(inc.as_str())
        {
            return false;
        }
        if let Some(p) = &f.pattern
            && t.pattern.map(|x| format!("{x:016x}")).as_deref() != Some(p.as_str())
        {
            return false;
        }
        if let Some(v) = f.id_value.as_deref().filter(|v| !v.is_empty())
            && !e.ids.iter().any(|i| i.value == v)
            && !e.message.contains(v)
        {
            return false;
        }
        if let Some(min) = f.min_level
            && !e.level.is_some_and(|l| l >= min)
        {
            return false;
        }
        if let Some(s) = f.stream.as_deref().filter(|s| !s.is_empty())
            && e.stream != s
        {
            return false;
        }
        if let Some(t) = f.text.as_deref().filter(|t| !t.is_empty())
            && !e.message.to_lowercase().contains(&t.to_lowercase())
        {
            return false;
        }
        true
    }

    pub fn page(&self, f: &PageFilter, offset: usize, limit: usize) -> Page {
        let limit = limit.clamp(1, MAX_PAGE);
        let order: Box<dyn Iterator<Item = usize>> = if f.oldest_first {
            Box::new(0..self.events.len())
        } else {
            Box::new((0..self.events.len()).rev())
        };
        let mut total = 0;
        let mut rows = Vec::new();
        for i in order {
            if !self.matches(i, f) {
                continue;
            }
            if total >= offset && rows.len() < limit {
                rows.push(self.view(i));
            }
            total += 1;
        }
        Page {
            total_matching: total,
            offset,
            rows,
        }
    }

    /// Full event. `reveal` returns the unredacted text for this one event only.
    pub fn detail(&self, idx: usize, reveal: bool) -> Option<EventDetail> {
        let e = self.events.get(idx)?;
        Some(EventDetail {
            view: self.view(idx),
            message: if reveal {
                e.message.clone()
            } else {
                redact(&e.message).into_owned()
            },
            fields: e
                .fields
                .as_ref()
                .map(|f| if reveal { f.clone() } else { redact_json(f) }),
            raw_ref: e.raw_ref.clone(),
            ingestion_ms: e.ingestion_ms,
            truncated: e.truncated,
            revealed: reveal,
        })
    }
}

#[cfg(test)]
mod tests {
    use strata_evidence_sources::{IdKind, IdProvenance, TsProvenance};

    use super::*;

    fn ev(id: &str, ts: i64, msg: &str, req: Option<&str>) -> EvidenceEvent {
        EvidenceEvent {
            source_id: "s".into(),
            event_id: id.into(),
            timestamp_ms: ts,
            ts_provenance: TsProvenance::SourceTimestamp,
            ingestion_ms: None,
            level: strata_evidence_sources::parse::parse_line(msg).level,
            message: msg.into(),
            truncated: false,
            fields: None,
            stream: "st".into(),
            group: "/g".into(),
            raw_ref: RawRef::File {
                path: "x".into(),
                byte_offset: 0,
                byte_len: 0,
            },
            ids: req
                .map(|r| {
                    vec![ExtractedId {
                        kind: IdKind::Request,
                        value: r.into(),
                        source: "f".into(),
                        provenance: IdProvenance::Field,
                    }]
                })
                .unwrap_or_default(),
            joined: 1,
        }
    }

    fn set() -> ResultSet {
        ResultSet::build(
            vec![
                ev("1", 1000, "INFO login ok for bob@example.com", Some("r1")),
                ev("2", 2000, "ERROR charge failed order 5", Some("r1")),
                ev("3", 3000, "ERROR charge failed order 6", Some("r2")),
                ev("3", 3000, "ERROR charge failed order 6", Some("r2")), // duplicate id
                ev("4", 8000, "Traceback (most recent call last):", None),
                ev("5", 8001, "  File \"/app/x.py\", line 1, in f", None),
                ev("6", 8002, "    g()", None),
                ev("7", 8003, "ValueError: bad", None),
            ],
            0,
            10_000,
            1000,
        )
    }

    #[test]
    fn builds_dedups_and_joins() {
        let r = set();
        assert_eq!(
            r.len(),
            4,
            "duplicate dropped, 4 traceback lines joined into 1"
        );
        assert_eq!(r.analysis().incidents.len(), 2);
    }

    #[test]
    fn pages_newest_first_and_filters() {
        let r = set();
        let all = r.page(&PageFilter::default(), 0, 10);
        assert_eq!(all.total_matching, 4);
        assert!(all.rows[0].preview.starts_with("Traceback"));
        let by_req = r.page(
            &PageFilter {
                id_value: Some("r1".into()),
                ..Default::default()
            },
            0,
            10,
        );
        assert_eq!(by_req.total_matching, 2);
        let charge = r
            .analysis()
            .incidents
            .iter()
            .find(|i| i.count == 2)
            .expect("charge incident");
        let by_inc = r.page(
            &PageFilter {
                incident: Some(charge.id.clone()),
                ..Default::default()
            },
            0,
            10,
        );
        assert_eq!(by_inc.total_matching, 2);
        let errors = r.page(
            &PageFilter {
                min_level: Some(Level::Error),
                ..Default::default()
            },
            0,
            1,
        );
        assert_eq!(errors.total_matching, 3);
        assert_eq!(errors.rows.len(), 1);
    }

    #[test]
    fn views_are_redacted_unless_revealed() {
        let r = set();
        let p = r.page(
            &PageFilter {
                oldest_first: true,
                ..Default::default()
            },
            0,
            1,
        );
        assert!(p.rows[0].preview.contains("<email>"));
        let d = r.detail(p.rows[0].idx, false).expect("detail");
        assert!(!d.message.contains("bob@example.com"));
        let d = r.detail(p.rows[0].idx, true).expect("detail");
        assert!(d.message.contains("bob@example.com") && d.revealed);
    }

    #[test]
    fn level_filter_runs_after_joining() {
        let events = vec![
            ev("1", 0, "INFO hello", None),
            ev("2", 10, "ERROR task failed", None),
            ev("3", 11, "Traceback (most recent call last):", None),
            ev("4", 12, "  File \"/app/t.py\", line 3, in run", None),
            ev("5", 13, "    go()", None),
            ev("6", 14, "KeyError: 'email'", None),
        ];
        let f = CommonFilter {
            min_level: Some(Level::Error),
            ..Default::default()
        };
        let r = ResultSet::build_filtered(events, 0, 100, 100, &f);
        assert_eq!(r.len(), 1);
        let inc = &r.analysis().incidents[0];
        assert_eq!(inc.title, "KeyError in app/t.py:run");
    }

    #[test]
    fn keeps_newest_when_over_cap() {
        let events = (0..100)
            .map(|i| ev(&i.to_string(), i, "INFO x", None))
            .collect();
        let r = ResultSet::build(events, 0, 100, 10);
        assert_eq!(r.len(), 10);
        assert_eq!(
            r.page(&PageFilter::default(), 0, 1).rows[0].timestamp_ms,
            99
        );
    }

    #[test]
    fn open_ended_range_follows_the_data() {
        let day = 86_400_000;
        let evs: Vec<_> = (0..100)
            .map(|i| {
                ev(
                    &format!("e{i}"),
                    1_700_000_000_000 + i * 60_000,
                    "INFO ok",
                    None,
                )
            })
            .collect();
        // "All time": the histogram spans the data (100 minutes), not 0..2^61.
        let rs = ResultSet::build(evs.clone(), 0, i64::MAX / 4, 1000);
        let a = rs.analysis();
        assert_eq!(a.histogram[0].start_ms, 1_700_000_000_000);
        assert!(a.histogram.iter().filter(|b| b.info > 0).count() > 10);
        // A bounded request keeps its own range even when the data is sparse.
        let start = 1_700_000_000_000 - day;
        let rs = ResultSet::build(evs, start, start + 2 * day, 1000);
        assert_eq!(rs.analysis().histogram[0].start_ms, start);
    }
}
