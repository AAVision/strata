//! Correlation: which log or trace records reference which database rows
//! (roadmap Phase 5e). Read-only and explicit about its assumptions.
//!
//! 1. **Mapping** entity ids (`order_id`) to tables (`shop.orders`) by name,
//!    only for tables with a single-column primary key. Mappings are
//!    INFERRED; the user can confirm or override them.
//! 2. **Candidates**: every extracted entity id whose value fits the key type.
//! 3. **Verification**: one batched primary-key lookup per table
//!    (`pk = ANY($1)`), through [`RowLookup`].
//! 4. **Links**: the id matched an existing row (INFERRED: the mapping is a
//!    guess even when the value matches). References to absent rows are
//!    reported separately. Weak ids (integers under 6 digits) carry the
//!    `WEAK_ID` caveat; events earlier than the row's creation (more than
//!    one hour) are flagged.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use strata_core::{Claim, ClaimBuilder, ClaimKind, Confidence, Evidence, LimitCode, Subject};
use strata_evidence_sources::{EvidenceEvent, IdKind};
use strata_profiler::schema::{CatalogSnapshot, Table};

pub mod pg;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyType {
    Integer,
    Uuid,
    Text,
}

impl KeyType {
    pub fn from_pg(t: &str) -> KeyType {
        match t.to_ascii_lowercase().as_str() {
            "bigint" | "integer" | "smallint" => KeyType::Integer,
            "uuid" => KeyType::Uuid,
            _ => KeyType::Text,
        }
    }

    pub fn fits(self, v: &str) -> bool {
        match self {
            KeyType::Integer => {
                !v.is_empty() && v.len() <= 19 && v.bytes().all(|b| b.is_ascii_digit())
            }
            KeyType::Uuid => {
                v.len() == 36
                    && v.chars().enumerate().all(|(i, c)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            c == '-'
                        } else {
                            c.is_ascii_hexdigit()
                        }
                    })
            }
            KeyType::Text => !v.is_empty() && v.len() <= 256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityMap {
    /// Entity name as extracted (`order` from `order_id`).
    pub entity: String,
    /// `schema.table`
    pub table: String,
    pub column: String,
    pub data_type: String,
    pub key_type: KeyType,
    /// `name` (inferred from table/entity names) or `user`.
    pub how: String,
}

fn plural_forms(e: &str) -> Vec<String> {
    let mut v = vec![format!("{e}s"), e.to_owned(), format!("{e}es")];
    if let Some(stem) = e.strip_suffix('y') {
        v.push(format!("{stem}ies"));
    }
    v
}

/// Propose a table for each entity name seen. Ambiguity across schemas is
/// resolved by preferring the schema with the most matches; ties are skipped.
pub fn propose(snap: &CatalogSnapshot, entities: &BTreeSet<String>) -> Vec<EntityMap> {
    let mut out = Vec::new();
    for e in entities {
        let forms = plural_forms(e);
        let cands: Vec<&Table> = snap
            .tables
            .iter()
            .filter(|t| {
                (t.kind == "r" || t.kind == "p")
                    && t.primary_key.len() == 1
                    && forms.iter().any(|f| f == &t.name)
            })
            .collect();
        let pick = match cands.as_slice() {
            [t] => Some(*t),
            [] => None,
            many => {
                // Prefer `public`, then a unique non-system schema.
                many.iter()
                    .find(|t| t.schema == "public")
                    .copied()
                    .or_else(|| {
                        let schemas: BTreeSet<&str> =
                            many.iter().map(|t| t.schema.as_str()).collect();
                        (schemas.len() == 1).then(|| many[0])
                    })
            }
        };
        if let Some(t) = pick {
            let col = &t.primary_key[0];
            let dt = t
                .columns
                .iter()
                .find(|c| &c.name == col)
                .map(|c| c.data_type.clone())
                .unwrap_or_default();
            out.push(EntityMap {
                entity: e.clone(),
                table: t.qualified_name(),
                column: col.clone(),
                key_type: KeyType::from_pg(&dt),
                data_type: dt,
                how: "name".into(),
            });
        }
    }
    out
}

/// Existence (and creation time, when the table has a time axis) of rows.
pub trait RowLookup: Send {
    /// For each key that exists: `Some(created_us)` or `None` when unknown.
    fn lookup<'a>(
        &'a mut self,
        map: &'a EntityMap,
        keys: &'a [String],
    ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub event_id: String,
    pub source_id: String,
    pub event_ts_ms: i64,
    pub table: String,
    pub key: String,
    /// Field or pattern the id came from (`order_id`, `order_id text`).
    pub via: String,
    pub exists: bool,
    pub weak: bool,
    pub row_created_us: Option<i64>,
    /// The event is more than an hour earlier than the row's creation time.
    pub before_row: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CorrelationReport {
    pub mappings: Vec<EntityMap>,
    pub links: Vec<Link>,
    /// Entity names seen with no table mapping, and how often.
    pub unmapped: BTreeMap<String, u64>,
    /// Ids whose value did not fit the key type (e.g. `order_id=abc` for a bigint key).
    pub type_mismatch: u64,
    pub events: u64,
    pub lookups: u32,
    pub claims: Vec<Claim>,
    pub truncated: bool,
}

/// Bound on distinct keys verified per table in one run.
pub const MAX_KEYS_PER_TABLE: usize = 100_000;

pub fn is_weak(kt: KeyType, v: &str) -> bool {
    kt == KeyType::Integer && v.len() < 6
}

pub async fn correlate(
    events: &[EvidenceEvent],
    mappings: Vec<EntityMap>,
    lookup: &mut dyn RowLookup,
) -> Result<CorrelationReport, String> {
    let by_entity: HashMap<&str, &EntityMap> =
        mappings.iter().map(|m| (m.entity.as_str(), m)).collect();
    let mut rep = CorrelationReport {
        events: events.len() as u64,
        ..CorrelationReport::default()
    };
    // (map idx) -> distinct keys
    let mut keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut cands: Vec<(usize, String, String)> = Vec::new(); // (event idx, table, key, via)
    let mut vias: Vec<String> = Vec::new();
    for (i, ev) in events.iter().enumerate() {
        for id in &ev.ids {
            let IdKind::Entity(name) = &id.kind else {
                continue;
            };
            let Some(m) = by_entity.get(name.as_str()) else {
                *rep.unmapped.entry(name.clone()).or_default() += 1;
                continue;
            };
            if !m.key_type.fits(&id.value) {
                rep.type_mismatch += 1;
                continue;
            }
            let set = keys.entry(m.table.clone()).or_default();
            if set.len() >= MAX_KEYS_PER_TABLE && !set.contains(&id.value) {
                rep.truncated = true;
                continue;
            }
            set.insert(id.value.clone());
            cands.push((i, m.table.clone(), id.value.clone()));
            vias.push(id.source.clone());
        }
    }
    let mut found: HashMap<(String, String), Option<i64>> = HashMap::new();
    for m in &mappings {
        let Some(ks) = keys.get(&m.table) else {
            continue;
        };
        let ks: Vec<String> = ks.iter().cloned().collect();
        for chunk in ks.chunks(1000) {
            let r = lookup.lookup(m, chunk).await?;
            rep.lookups += 1;
            for (k, created) in r {
                found.insert((m.table.clone(), k), created);
            }
        }
    }
    for ((i, table, key), via) in cands.into_iter().zip(vias) {
        let ev = &events[i];
        let kt = mappings
            .iter()
            .find(|m| m.table == table)
            .map_or(KeyType::Text, |m| m.key_type);
        let created = found.get(&(table.clone(), key.clone()));
        let row_created_us = created.copied().flatten();
        rep.links.push(Link {
            event_id: ev.event_id.clone(),
            source_id: ev.source_id.clone(),
            event_ts_ms: ev.timestamp_ms,
            weak: is_weak(kt, &key),
            exists: created.is_some(),
            before_row: row_created_us.is_some_and(|c| ev.timestamp_ms * 1000 < c - 3_600_000_000),
            row_created_us,
            table,
            key,
            via,
        });
    }
    rep.claims = claims(&rep);
    rep.mappings = mappings;
    Ok(rep)
}

fn split(t: &str) -> (String, String) {
    t.split_once('.')
        .map_or((String::new(), t.to_owned()), |(a, b)| {
            (a.to_owned(), b.to_owned())
        })
}

/// Summary claims per table, plus one claim per missing-row reference (first 100).
fn claims(rep: &CorrelationReport) -> Vec<Claim> {
    let mut out = Vec::new();
    let mut per: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new(); // (links to existing, missing, weak)
    for l in &rep.links {
        let e = per.entry(l.table.as_str()).or_default();
        if l.exists {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
        if l.weak {
            e.2 += 1;
        }
    }
    for (table, (ok, missing, weak)) in &per {
        let (schema, t) = split(table);
        let mut b = ClaimBuilder::inferred(
            ClaimKind::EvidenceLink,
            Subject::Table {
                schema: schema.clone(),
                table: t.clone(),
            },
            Confidence::clamped(if *weak > 0 { 0.6 } else { 0.8 }),
            "correlate",
        )
        .param("source", "evidence")
        .param("record", format!("{} records", ok + missing))
        .param(
            "row",
            format!("{ok} existing row(s) of {table} ({missing} reference(s) to absent rows)"),
        )
        .param("via", "entity ids mapped by name")
        .evidence(Evidence::Aggregate {
            query_id: "correlate.lookup".into(),
            metric: format!("links[{table}]"),
            value: *ok as f64,
        })
        .caveat(LimitCode::LogsOnlyWhatWasLogged)
        .caveat(LimitCode::NoCauses);
        if *weak > 0 {
            b = b.caveat(LimitCode::WeakId);
        }
        if let Ok(c) = b.build() {
            out.push(c);
        }
    }
    for l in rep.links.iter().filter(|l| !l.exists).take(100) {
        let (schema, t) = split(&l.table);
        if let Ok(c) = ClaimBuilder::inferred(
            ClaimKind::EvidenceLink,
            Subject::Row {
                schema: schema.clone(),
                table: t.clone(),
                pk: l.key.clone(),
            },
            Confidence::clamped(0.7),
            "correlate",
        )
        .param("source", &l.source_id)
        .param("record", &l.event_id)
        .param("row", format!("{} key {} (no such row)", l.table, l.key))
        .param("via", &l.via)
        .evidence(Evidence::Absence {
            what: format!("{} key {}", l.table, l.key),
            searched: "primary-key lookup".into(),
        })
        .build()
        {
            out.push(c);
        }
    }
    out
}

/// Precision/recall against labelled references: `(line, table, key, exists)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LinkScore {
    pub predicted: usize,
    pub truth: usize,
    pub correct: usize,
    pub precision: f64,
    pub recall: f64,
    pub missing_predicted: usize,
    pub missing_truth: usize,
    pub missing_correct: usize,
    pub weak_links: usize,
}

pub fn score(
    pred: &[(u64, String, String, bool, bool)],
    truth: &[(u64, String, String, bool)],
) -> LinkScore {
    let t: BTreeSet<(u64, &str, &str)> = truth
        .iter()
        .map(|(l, t, k, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let tm: BTreeSet<(u64, &str, &str)> = truth
        .iter()
        .filter(|x| !x.3)
        .map(|(l, t, k, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let p: BTreeSet<(u64, &str, &str)> = pred
        .iter()
        .map(|(l, t, k, _, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let pm: BTreeSet<(u64, &str, &str)> = pred
        .iter()
        .filter(|x| !x.3)
        .map(|(l, t, k, _, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let correct = p.intersection(&t).count();
    let mc = pm.intersection(&tm).count();
    LinkScore {
        predicted: p.len(),
        truth: t.len(),
        correct,
        precision: if p.is_empty() {
            0.0
        } else {
            correct as f64 / p.len() as f64
        },
        recall: if t.is_empty() {
            0.0
        } else {
            correct as f64 / t.len() as f64
        },
        missing_predicted: pm.len(),
        missing_truth: tm.len(),
        missing_correct: mc,
        weak_links: pred.iter().filter(|x| x.4).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_types_and_weakness() {
        assert!(KeyType::Integer.fits("123"));
        assert!(!KeyType::Integer.fits("12a"));
        assert!(KeyType::Uuid.fits("0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(!KeyType::Uuid.fits("0f8fad5b"));
        assert!(is_weak(KeyType::Integer, "4242"));
        assert!(!is_weak(KeyType::Integer, "424242"));
        assert!(!is_weak(KeyType::Uuid, "x"));
        assert_eq!(
            plural_forms("category"),
            vec!["categorys", "category", "categoryes", "categories"]
        );
    }
}
