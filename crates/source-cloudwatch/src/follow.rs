//! Follow mode: poll FilterLogEvents with an overlap window and dedup by
//! eventId, so events that arrive late (ingested after their timestamp) are
//! still picked up, and nothing is shown twice. Possible gaps are reported,
//! never hidden (docs/evidence-sources.md §5).

use std::collections::HashMap;

use serde::Serialize;
use stratadb_evidence_sources::{EvidenceEvent, SourceError};

use crate::api::Api;
use crate::query::{PAGE_LIMIT, to_event};

/// Default overlap re-read on every poll.
pub const DEFAULT_OVERLAP_MS: i64 = 5 * 60 * 1000;
/// Bound on remembered event ids.
pub const MAX_SEEN: usize = 200_000;
/// Pages per group per poll (bounded; the next poll continues from the overlap).
const MAX_PAGES_PER_POLL: u32 = 20;

#[derive(Debug, Clone, Serialize)]
pub struct FollowBatch {
    pub events: Vec<EvidenceEvent>,
    /// Ranges where events may have been missed (late beyond overlap, page cap hit, memory cap hit).
    pub possible_gaps: Vec<String>,
    pub api_calls: u32,
    pub high_water_ms: i64,
}

/// In-memory follow state for one set of log groups.
#[derive(Debug)]
pub struct Follower {
    source_id: String,
    groups: Vec<String>,
    pattern: Option<String>,
    overlap_ms: i64,
    high_water_ms: i64,
    /// Never read before this (the overlap must not reach back past the follow start).
    floor_ms: i64,
    seen: HashMap<String, i64>,
}

impl Follower {
    pub fn new(
        source_id: &str,
        groups: Vec<String>,
        pattern: Option<String>,
        start_ms: i64,
        overlap_ms: i64,
    ) -> Self {
        Self {
            source_id: source_id.to_owned(),
            groups,
            pattern,
            overlap_ms: overlap_ms.max(10_000),
            high_water_ms: start_ms,
            floor_ms: start_ms,
            seen: HashMap::new(),
        }
    }

    pub fn high_water_ms(&self) -> i64 {
        self.high_water_ms
    }

    /// Accept a page of events: returns the new ones and notes on possible gaps.
    pub fn accept(
        &mut self,
        events: Vec<EvidenceEvent>,
        gaps: &mut Vec<String>,
    ) -> Vec<EvidenceEvent> {
        let mut fresh = Vec::new();
        for ev in events {
            if self.seen.contains_key(&ev.event_id) {
                continue;
            }
            if let Some(ing) = ev.ingestion_ms {
                let lag = ing - ev.timestamp_ms;
                if lag > self.overlap_ms {
                    gaps.push(format!(
                        "an event arrived {}s after its timestamp (more than the {}s overlap); earlier late events may have been missed",
                        lag / 1000,
                        self.overlap_ms / 1000
                    ));
                }
            }
            self.high_water_ms = self.high_water_ms.max(ev.timestamp_ms);
            self.seen.insert(ev.event_id.clone(), ev.timestamp_ms);
            fresh.push(ev);
        }
        // Forget ids that fell out of the overlap window.
        let horizon = self.high_water_ms - self.overlap_ms;
        self.seen.retain(|_, ts| *ts >= horizon);
        if self.seen.len() > MAX_SEEN {
            let mut ts: Vec<i64> = self.seen.values().copied().collect();
            ts.sort_unstable();
            let cut = ts[ts.len() - MAX_SEEN];
            self.seen.retain(|_, t| *t >= cut);
            gaps.push(
                "dedup memory cap reached; duplicates are possible for very high volumes".into(),
            );
        }
        fresh.sort_by_key(|e| e.timestamp_ms);
        fresh
    }

    /// One poll: read [high_water - overlap, now] for each group.
    pub async fn poll(&mut self, api: &Api, now_ms: i64) -> Result<FollowBatch, SourceError> {
        let start = (self.high_water_ms - self.overlap_ms).max(self.floor_ms);
        let mut gaps = Vec::new();
        let mut api_calls = 0u32;
        let mut all = Vec::new();
        for g in self.groups.clone() {
            let mut token = None;
            let mut pages = 0;
            loop {
                let page = api
                    .filter_log_events(
                        &g,
                        start,
                        now_ms,
                        self.pattern.as_deref(),
                        PAGE_LIMIT,
                        token.take(),
                    )
                    .await?;
                api_calls += 1;
                pages += 1;
                all.extend(
                    page.events()
                        .iter()
                        .map(|fe| to_event(&self.source_id, api.region(), &g, fe)),
                );
                match page.next_token() {
                    Some(t) if !t.is_empty() && pages < MAX_PAGES_PER_POLL => {
                        token = Some(t.to_owned())
                    }
                    Some(t) if !t.is_empty() => {
                        gaps.push(format!("{g}: more than {MAX_PAGES_PER_POLL} pages in one poll; the rest is read on the next poll"));
                        break;
                    }
                    _ => break,
                }
            }
        }
        let events = self.accept(all, &mut gaps);
        gaps.dedup();
        Ok(FollowBatch {
            events,
            possible_gaps: gaps,
            api_calls,
            high_water_ms: self.high_water_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use stratadb_evidence_sources::{RawRef, TsProvenance};

    use super::*;

    fn ev(id: &str, ts: i64, ing: i64) -> EvidenceEvent {
        EvidenceEvent {
            source_id: "s".into(),
            event_id: id.into(),
            timestamp_ms: ts,
            ts_provenance: TsProvenance::SourceTimestamp,
            ingestion_ms: Some(ing),
            level: None,
            message: id.into(),
            truncated: false,
            fields: None,
            stream: "st".into(),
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
    fn overlapping_polls_never_duplicate_and_late_events_are_kept() {
        let mut f = Follower::new("s", vec!["g".into()], None, 0, 60_000);
        let mut gaps = vec![];
        let a = f.accept(vec![ev("1", 1000, 1000), ev("2", 2000, 2000)], &mut gaps);
        assert_eq!(a.len(), 2);
        // Second poll re-reads the overlap: 1 and 2 again, plus a late event 3 timestamped before 2.
        let b = f.accept(
            vec![
                ev("1", 1000, 1000),
                ev("3", 1500, 30_000),
                ev("2", 2000, 2000),
            ],
            &mut gaps,
        );
        assert_eq!(
            b.iter().map(|e| e.event_id.as_str()).collect::<Vec<_>>(),
            vec!["3"]
        );
        assert!(gaps.is_empty());
    }

    #[test]
    fn very_late_events_raise_a_gap_warning() {
        let mut f = Follower::new("s", vec!["g".into()], None, 0, 60_000);
        let mut gaps = vec![];
        f.accept(vec![ev("x", 1000, 1000 + 120_000)], &mut gaps);
        assert_eq!(gaps.len(), 1);
    }

    #[test]
    fn seen_set_is_pruned_to_the_overlap_window() {
        let mut f = Follower::new("s", vec!["g".into()], None, 0, 10_000);
        let mut gaps = vec![];
        f.accept(
            (0..100)
                .map(|i| ev(&i.to_string(), i * 1000, i * 1000))
                .collect(),
            &mut gaps,
        );
        assert!(
            f.seen.len() <= 11,
            "only ids within the overlap are kept, got {}",
            f.seen.len()
        );
    }
}
