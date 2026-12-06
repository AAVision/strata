//! One pass over a result set: incidents, patterns, level histogram, facets.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use stratadb_evidence_sources::{EvidenceEvent, IdKind, Level};

use crate::{Category, classify, fnv1a, template};

pub const MAX_INCIDENTS: usize = 10_000;
pub const MAX_PATTERNS: usize = 5_000;
const MAX_SAMPLES: usize = 20;
const MAX_REQUEST_IDS: usize = 10;
const MAX_STREAMS_PER_ITEM: usize = 10;
const MAX_FACET_KEYS: usize = 2_000;
/// Buckets in the overall histogram and in each sparkline.
pub const HISTOGRAM_BUCKETS: usize = 60;
pub const SPARK_BUCKETS: usize = 24;

/// Which incident (fingerprint) or pattern (template key) an event was assigned to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Assignment {
    pub incident: Option<u64>,
    pub pattern: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bucket {
    pub start_ms: i64,
    pub error: u32,
    pub warn: u32,
    pub info: u32,
    pub other: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    /// Hex fingerprint: identical fingerprint = same incident.
    pub id: String,
    pub category: Category,
    pub title: String,
    pub exception_type: Option<String>,
    pub frames: Vec<String>,
    pub detail: String,
    pub count: u64,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub max_level: Option<Level>,
    pub streams: Vec<String>,
    pub streams_more: bool,
    pub groups: Vec<String>,
    /// Index (into the result buffer) of a representative event.
    pub representative: usize,
    pub samples: Vec<usize>,
    /// Request ids seen with this incident (for pivoting), capped.
    pub request_ids: Vec<String>,
    pub spark: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: String,
    pub template: String,
    pub count: u64,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub max_level: Option<Level>,
    pub sample: usize,
    pub spark: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facet {
    pub value: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Analysis {
    pub total_events: u64,
    pub error_events: u64,
    pub histogram: Vec<Bucket>,
    pub bucket_ms: i64,
    pub incidents: Vec<Incident>,
    pub incidents_overflow: u64,
    pub patterns: Vec<Pattern>,
    pub patterns_overflow: u64,
    pub levels: Vec<Facet>,
    pub streams: Vec<Facet>,
    pub groups: Vec<Facet>,
    pub id_kinds: Vec<Facet>,
}

/// Incremental analyzer with bounded memory.
#[derive(Debug)]
pub struct Analyzer {
    start_ms: i64,
    end_ms: i64,
    bucket_ms: i64,
    histogram: Vec<Bucket>,
    incidents: HashMap<u64, Incident>,
    incidents_overflow: u64,
    patterns: HashMap<u64, Pattern>,
    patterns_overflow: u64,
    levels: BTreeMap<String, u64>,
    streams: HashMap<String, u64>,
    groups: HashMap<String, u64>,
    id_kinds: BTreeMap<String, u64>,
    total: u64,
    errors: u64,
}

fn spark_idx(start: i64, end: i64, t: i64) -> usize {
    let span = (end - start).max(1);
    (((t - start).clamp(0, span - 1) as i128 * SPARK_BUCKETS as i128 / span as i128) as usize)
        .min(SPARK_BUCKETS - 1)
}

fn bump(map: &mut HashMap<String, u64>, key: &str) {
    if let Some(v) = map.get_mut(key) {
        *v += 1;
    } else if map.len() < MAX_FACET_KEYS {
        map.insert(key.to_owned(), 1);
    }
}

fn top(map: HashMap<String, u64>, n: usize) -> Vec<Facet> {
    let mut v: Vec<Facet> = map
        .into_iter()
        .map(|(value, count)| Facet { value, count })
        .collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then(a.value.cmp(&b.value)));
    v.truncate(n);
    v
}

fn id_kind_name(k: &IdKind) -> String {
    match k {
        IdKind::Request => "request".into(),
        IdKind::Trace => "trace".into(),
        IdKind::Span => "span".into(),
        IdKind::Task => "task".into(),
        IdKind::Entity(e) => format!("{e}_id"),
    }
}

impl Analyzer {
    pub fn new(start_ms: i64, end_ms: i64) -> Self {
        let end_ms = end_ms.max(start_ms + 1);
        let bucket_ms = ((end_ms - start_ms) / HISTOGRAM_BUCKETS as i64).max(1);
        let histogram = (0..HISTOGRAM_BUCKETS)
            .map(|i| Bucket {
                start_ms: start_ms + i as i64 * bucket_ms,
                ..Bucket::default()
            })
            .collect();
        Self {
            start_ms,
            end_ms,
            bucket_ms,
            histogram,
            incidents: HashMap::new(),
            incidents_overflow: 0,
            patterns: HashMap::new(),
            patterns_overflow: 0,
            levels: BTreeMap::new(),
            streams: HashMap::new(),
            groups: HashMap::new(),
            id_kinds: BTreeMap::new(),
            total: 0,
            errors: 0,
        }
    }

    /// Add the event at buffer position `idx`. Returns which incident or pattern it joined.
    pub fn add(&mut self, idx: usize, ev: &EvidenceEvent) -> Assignment {
        self.total += 1;
        let t = ev.timestamp_ms;
        let b = (((t - self.start_ms).max(0) / self.bucket_ms) as usize).min(HISTOGRAM_BUCKETS - 1);
        let bucket = &mut self.histogram[b];
        match ev.level {
            Some(l) if l.is_error() => bucket.error += 1,
            Some(Level::Warn) => bucket.warn += 1,
            Some(Level::Info) => bucket.info += 1,
            _ => bucket.other += 1,
        }
        let lname = ev
            .level
            .map(|l| format!("{l:?}").to_lowercase())
            .unwrap_or_else(|| "none".into());
        *self.levels.entry(lname).or_default() += 1;
        bump(&mut self.streams, &ev.stream);
        bump(&mut self.groups, &ev.group);
        for id in &ev.ids {
            *self.id_kinds.entry(id_kind_name(&id.kind)).or_default() += 1;
        }
        let si = spark_idx(self.start_ms, self.end_ms, t);

        if let Some(sig) = classify(ev) {
            self.errors += 1;
            let full = self.incidents.len() >= MAX_INCIDENTS;
            let entry = match self.incidents.get_mut(&sig.fingerprint) {
                Some(e) => Some(e),
                None if full => None,
                None => Some(
                    self.incidents
                        .entry(sig.fingerprint)
                        .or_insert_with(|| Incident {
                            id: format!("{:016x}", sig.fingerprint),
                            category: sig.category,
                            title: sig.title.clone(),
                            exception_type: sig.exception_type.clone(),
                            frames: sig.frames.clone(),
                            detail: sig.detail.clone(),
                            count: 0,
                            first_seen_ms: t,
                            last_seen_ms: t,
                            max_level: ev.level,
                            streams: Vec::new(),
                            streams_more: false,
                            groups: Vec::new(),
                            representative: idx,
                            samples: Vec::new(),
                            request_ids: Vec::new(),
                            spark: vec![0; SPARK_BUCKETS],
                        }),
                ),
            };
            match entry {
                Some(inc) => {
                    inc.count += 1;
                    inc.first_seen_ms = inc.first_seen_ms.min(t);
                    inc.last_seen_ms = inc.last_seen_ms.max(t);
                    inc.max_level = inc.max_level.max(ev.level);
                    inc.spark[si] += 1;
                    if inc.samples.len() < MAX_SAMPLES {
                        inc.samples.push(idx);
                    }
                    if !inc.streams.contains(&ev.stream) {
                        if inc.streams.len() < MAX_STREAMS_PER_ITEM {
                            inc.streams.push(ev.stream.clone());
                        } else {
                            inc.streams_more = true;
                        }
                    }
                    if !inc.groups.contains(&ev.group) && inc.groups.len() < MAX_STREAMS_PER_ITEM {
                        inc.groups.push(ev.group.clone());
                    }
                    for id in ev.ids.iter().filter(|i| i.kind == IdKind::Request) {
                        if inc.request_ids.len() < MAX_REQUEST_IDS
                            && !inc.request_ids.contains(&id.value)
                        {
                            inc.request_ids.push(id.value.clone());
                        }
                    }
                }
                None => {
                    self.incidents_overflow += 1;
                    return Assignment {
                        incident: None,
                        pattern: None,
                    };
                }
            }
            return Assignment {
                incident: Some(sig.fingerprint),
                pattern: None,
            };
        }

        let tpl = template(&ev.message);
        let key = fnv1a(tpl.as_bytes());
        let full = self.patterns.len() >= MAX_PATTERNS;
        match self.patterns.get_mut(&key) {
            Some(p) => {
                p.count += 1;
                p.first_seen_ms = p.first_seen_ms.min(t);
                p.last_seen_ms = p.last_seen_ms.max(t);
                p.max_level = p.max_level.max(ev.level);
                p.spark[si] += 1;
            }
            None if full => {
                self.patterns_overflow += 1;
                return Assignment {
                    incident: None,
                    pattern: None,
                };
            }
            None => {
                let mut spark = vec![0; SPARK_BUCKETS];
                spark[si] = 1;
                self.patterns.insert(
                    key,
                    Pattern {
                        id: format!("{key:016x}"),
                        template: tpl,
                        count: 1,
                        first_seen_ms: t,
                        last_seen_ms: t,
                        max_level: ev.level,
                        sample: idx,
                        spark,
                    },
                );
            }
        }
        Assignment {
            incident: None,
            pattern: Some(key),
        }
    }

    pub fn finish(self) -> Analysis {
        let mut incidents: Vec<Incident> = self.incidents.into_values().collect();
        incidents.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then(b.last_seen_ms.cmp(&a.last_seen_ms))
        });
        let mut patterns: Vec<Pattern> = self.patterns.into_values().collect();
        patterns.sort_by(|a, b| b.count.cmp(&a.count).then(a.template.cmp(&b.template)));
        Analysis {
            total_events: self.total,
            error_events: self.errors,
            histogram: self.histogram,
            bucket_ms: self.bucket_ms,
            incidents,
            incidents_overflow: self.incidents_overflow,
            patterns,
            patterns_overflow: self.patterns_overflow,
            levels: self
                .levels
                .into_iter()
                .map(|(value, count)| Facet { value, count })
                .collect(),
            streams: top(self.streams, 20),
            groups: top(self.groups, 20),
            id_kinds: self
                .id_kinds
                .into_iter()
                .map(|(value, count)| Facet { value, count })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use stratadb_evidence_sources::{ExtractedId, IdProvenance, RawRef, TsProvenance};

    use super::*;

    fn ev(ts: i64, stream: &str, msg: &str, req: Option<&str>) -> EvidenceEvent {
        EvidenceEvent {
            source_id: "s".into(),
            event_id: format!("{ts}"),
            timestamp_ms: ts,
            ts_provenance: TsProvenance::SourceTimestamp,
            ingestion_ms: None,
            level: stratadb_evidence_sources::parse::parse_line(msg).level,
            message: msg.into(),
            truncated: false,
            fields: None,
            stream: stream.into(),
            group: "/app".into(),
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

    #[test]
    fn thousands_of_duplicates_become_one_incident() {
        let mut a = Analyzer::new(0, 60_000);
        for i in 0..5000 {
            a.add(
                i,
                &ev(
                    i as i64 * 10,
                    if i % 2 == 0 { "s1" } else { "s2" },
                    &format!("ERROR failed to charge order {i}"),
                    Some(&format!("r{}", i % 3)),
                ),
            );
        }
        a.add(5000, &ev(100, "s1", "INFO all good in 3ms", None));
        a.add(5001, &ev(200, "s1", "INFO all good in 9ms", None));
        let r = a.finish();
        assert_eq!(r.total_events, 5002);
        assert_eq!(r.incidents.len(), 1);
        let inc = &r.incidents[0];
        assert_eq!(inc.count, 5000);
        assert_eq!(inc.samples.len(), MAX_SAMPLES);
        assert_eq!(inc.streams.len(), 2);
        assert_eq!(inc.request_ids.len(), 3);
        assert_eq!(inc.spark.iter().map(|&x| u64::from(x)).sum::<u64>(), 5000);
        assert_eq!(r.patterns.len(), 1);
        assert_eq!(r.patterns[0].count, 2);
        assert_eq!(
            r.histogram.iter().map(|b| u64::from(b.error)).sum::<u64>(),
            5000
        );
    }

    #[test]
    fn incident_table_is_bounded() {
        let mut a = Analyzer::new(0, 1);
        for i in 0..(MAX_INCIDENTS + 50) {
            // distinct exception types -> distinct fingerprints
            let tb = format!(
                "Traceback (most recent call last):\n  File \"/app/a.py\", line 1, in f{i}\n    x\nE{i}Error: boom"
            );
            a.add(i, &ev(0, "s", &tb, None));
        }
        let r = a.finish();
        assert_eq!(r.incidents.len(), MAX_INCIDENTS);
        assert_eq!(r.incidents_overflow, 50);
    }
}
