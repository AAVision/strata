//! Features: each column signature becomes one or more categorical count
//! vectors per window, so every detector is the same two-sample test.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::stats::Counts;
use crate::summary::{ColKind, ColumnSummary, OTHER, WindowSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// Distribution of (keyed-hashed) values: vocabulary changes.
    Values,
    /// Distribution of shape classes: format changes.
    Shapes,
    /// Null vs. non-null.
    Nulls,
    /// Leading/trailing/double whitespace vs. clean.
    Whitespace,
    /// Non-ASCII vs. ASCII.
    Encoding,
    /// `floor(log10 |x|)` bins: scale changes (e.g. cents → units).
    Magnitude,
    /// JSON key paths present.
    JsonKeys,
}

impl Feature {
    pub fn describe(self) -> &'static str {
        match self {
            Feature::Values => "value distribution",
            Feature::Shapes => "value format (shape classes)",
            Feature::Nulls => "null rate",
            Feature::Whitespace => "whitespace traits",
            Feature::Encoding => "non-ASCII rate",
            Feature::Magnitude => "numeric magnitude",
            Feature::JsonKeys => "JSON keys",
        }
    }
}

/// How a column is treated, decided from the sample (itself an inferred claim).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnClass {
    Categorical,
    /// Mostly-unique values with few shapes (ids, emails, phone numbers).
    IdentifierLike,
    /// Mostly-unique values with many shapes.
    FreeText,
    Json,
    /// Always null or a single value in the sample.
    Constant,
    /// Numbers whose window mean rises (or falls) almost every window: ids,
    /// foreign keys to sequences, counters. Their magnitude drifts by design.
    Sequential,
}

/// Window means move in one direction in at least 85% of steps (≥ 10 windows).
pub fn is_sequential(windows: &[WindowSummary], col: usize) -> bool {
    let means: Vec<f64> = windows
        .iter()
        .filter_map(|w| {
            w.columns[col]
                .numeric
                .as_ref()
                .filter(|n| n.parsed > 0)
                .map(|n| n.sum / f64::from(n.parsed))
        })
        .collect();
    if means.len() < 10 {
        return false;
    }
    let steps = means.len() - 1;
    let up = means.windows(2).filter(|w| w[1] > w[0]).count();
    let down = means.windows(2).filter(|w| w[1] < w[0]).count();
    if up.max(down) as f64 >= 0.85 * steps as f64 {
        return true;
    }
    // A smooth trend: strong rank correlation with the axis, and no single step
    // carrying more than 30% of the total (a step change is not a trend).
    let logs: Vec<f64> = means.iter().map(|m| m.abs().max(1e-12).log10()).collect();
    let n = logs.len();
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|a, b| logs[*a].total_cmp(&logs[*b]));
    let mut rank = vec![0.0; n];
    for (r, i) in idx.into_iter().enumerate() {
        rank[i] = r as f64;
    }
    let d2: f64 = rank
        .iter()
        .enumerate()
        .map(|(i, r)| (i as f64 - r).powi(2))
        .sum();
    let nf = n as f64;
    let rho = 1.0 - 6.0 * d2 / (nf * (nf * nf - 1.0));
    let range = logs.iter().copied().fold(f64::MIN, f64::max)
        - logs.iter().copied().fold(f64::MAX, f64::min);
    let max_step = logs
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f64::max);
    rho.abs() >= 0.9 && range > 0.0 && max_step <= 0.3 * range
}

/// Shapes are too diverse to compare (random tokens): on average more than
/// 10% of rows fall outside the top shapes of their window.
pub fn shapes_diverse(windows: &[WindowSummary], col: usize) -> bool {
    let (mut other, mut nn) = (0u64, 0u64);
    for w in windows {
        let c = &w.columns[col];
        other += u64::from(c.shapes_other);
        nn += u64::from(c.n.saturating_sub(c.nulls));
    }
    nn > 0 && other as f64 / nn as f64 > 0.1
}

pub fn classify(kind: ColKind, windows: &[WindowSummary], col: usize) -> ColumnClass {
    if kind == ColKind::Json {
        return ColumnClass::Json;
    }
    let (mut nonnull, mut distinct, mut top_shape, mut total_distinct_max) =
        (0u64, 0u64, 0u64, 0u32);
    for w in windows {
        let c = &w.columns[col];
        let nn = c.n.saturating_sub(c.nulls);
        nonnull += u64::from(nn);
        distinct += u64::from(c.distinct);
        top_shape += u64::from(c.shapes.first().map_or(0, |s| s.1));
        total_distinct_max = total_distinct_max.max(c.distinct);
    }
    if nonnull == 0 || total_distinct_max <= 1 {
        return ColumnClass::Constant;
    }
    if kind == ColKind::Numeric && is_sequential(windows, col) {
        return ColumnClass::Sequential;
    }
    let ratio = distinct as f64 / nonnull as f64;
    // `sampling-and-signatures.md` §6, applied per window: distinct > 0.5 × sampled rows
    // (the 1000 floor applies to full tables, not to window samples of a few hundred rows).
    if ratio > 0.5 && nonnull >= 20 {
        if top_shape as f64 / nonnull as f64 >= 0.5 {
            ColumnClass::IdentifierLike
        } else {
            ColumnClass::FreeText
        }
    } else {
        ColumnClass::Categorical
    }
}

/// Which features run for a column.
pub fn features_for(kind: ColKind, class: ColumnClass, diverse_shapes: bool) -> Vec<Feature> {
    let mut f = vec![Feature::Nulls];
    match class {
        ColumnClass::Constant | ColumnClass::Sequential => return f,
        ColumnClass::Json => {
            f.push(Feature::JsonKeys);
            f.push(Feature::Shapes);
            return f;
        }
        ColumnClass::Categorical => f.push(Feature::Values),
        ColumnClass::IdentifierLike | ColumnClass::FreeText => {}
    }
    if kind != ColKind::Bool && !diverse_shapes {
        f.push(Feature::Shapes);
    }
    if matches!(kind, ColKind::Text | ColKind::Other) {
        f.push(Feature::Whitespace);
        f.push(Feature::Encoding);
    }
    if kind == ColKind::Numeric {
        f.push(Feature::Magnitude);
    }
    f
}

/// Stable, unkeyed id for structural labels (shapes, key paths). These labels
/// carry format, not values, so they need no secret key.
pub fn label_id(s: &str) -> u64 {
    let h = blake3::hash(s.as_bytes());
    let mut b = [0u8; 8];
    b.copy_from_slice(&h.as_bytes()[..8]);
    u64::from_le_bytes(b).min(OTHER - 1)
}

/// Category labels seen while extracting, for descriptions.
#[derive(Debug, Default, Clone)]
pub struct Labels {
    pub map: HashMap<(Feature, u64), String>,
}

impl Labels {
    pub fn get(&self, f: Feature, id: u64) -> String {
        if id == OTHER {
            return "(other)".into();
        }
        if let Some(l) = self.map.get(&(f, id)) {
            return l.clone();
        }
        match f {
            Feature::Values => crate::hash::label(id),
            Feature::Nulls => if id == 1 { "null" } else { "not null" }.into(),
            Feature::Whitespace => if id == 1 { "extra whitespace" } else { "clean" }.into(),
            Feature::Encoding => if id == 1 { "non-ASCII" } else { "ASCII" }.into(),
            Feature::Magnitude => magnitude_label(id),
            _ => format!("#{id:x}"),
        }
    }
}

const MAG_OFFSET: i64 = 1000;
const MAG_UNPARSED: u64 = 5000;

fn magnitude_label(id: u64) -> String {
    if id == MAG_UNPARSED {
        return "not a number".into();
    }
    let b = id as i64 - MAG_OFFSET;
    if b == -99 {
        "0".into()
    } else {
        format!("10^{b}")
    }
}

/// Magnitude bin back from a category id (`None` for zero/unparsed).
pub fn magnitude_bin(id: u64) -> Option<i64> {
    if id == MAG_UNPARSED {
        return None;
    }
    let b = id as i64 - MAG_OFFSET;
    (b != -99).then_some(b)
}

/// Count vector for one feature of one column summary.
pub fn counts(f: Feature, c: &ColumnSummary, labels: &mut Labels) -> Counts {
    let mut out = Counts::new();
    let nn = f64::from(c.n.saturating_sub(c.nulls));
    match f {
        Feature::Values => {
            for (h, n) in &c.values {
                out.insert(*h, f64::from(*n));
                if let Some(l) = c.labels.get(h) {
                    labels.map.entry((f, *h)).or_insert_with(|| l.clone());
                }
            }
            if c.values_other > 0 {
                out.insert(OTHER, f64::from(c.values_other));
            }
        }
        Feature::Shapes => {
            for (s, n) in &c.shapes {
                let id = label_id(s);
                out.insert(id, f64::from(*n));
                labels.map.entry((f, id)).or_insert_with(|| s.clone());
            }
            if c.shapes_other > 0 {
                out.insert(OTHER, f64::from(c.shapes_other));
            }
        }
        Feature::Nulls => {
            out.insert(0, nn);
            out.insert(1, f64::from(c.nulls));
        }
        Feature::Whitespace => {
            let t = &c.traits;
            let dirty = f64::from(t.leading_ws.max(t.trailing_ws).max(t.double_space)).min(nn);
            out.insert(0, nn - dirty);
            out.insert(1, dirty);
        }
        Feature::Encoding => {
            let na = f64::from(c.traits.non_ascii).min(nn);
            out.insert(0, nn - na);
            out.insert(1, na);
        }
        Feature::Magnitude => {
            if let Some(n) = &c.numeric {
                for (b, k) in &n.magnitude {
                    out.insert((i64::from(*b) + MAG_OFFSET) as u64, f64::from(*k));
                }
                let unparsed = nn - f64::from(n.parsed);
                if unparsed > 0.0 {
                    out.insert(MAG_UNPARSED, unparsed);
                }
            }
        }
        Feature::JsonKeys => {
            if let Some(j) = &c.json {
                for (k, n) in &j.keys {
                    let id = label_id(k);
                    out.insert(id, f64::from(*n));
                    labels.map.entry((f, id)).or_insert_with(|| k.clone());
                }
                if j.keys_other > 0 {
                    out.insert(OTHER, f64::from(j.keys_other));
                }
            }
        }
    }
    out.retain(|_, v| *v > 0.0);
    out
}
