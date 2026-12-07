//! Table-level era analysis: columns → feature series → change points →
//! multiple-testing control → merged table boundaries with before/after
//! descriptions and a confidence score (`eras-design.md` §1.5–2).

use serde::{Deserialize, Serialize};
use strata_core::Band;

use crate::axis::{self, Axis};
use crate::detect::{Change, DetectParams, Fossil, changes, fossils};
use crate::features::{self, ColumnClass, Feature, Labels, counts, features_for, magnitude_bin};
use crate::stats::{Counts, bh_adjust_m, total};
use crate::summary::{ColumnSpec, WindowSummary};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub lo: i64,
    pub hi: i64,
    pub rows: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: crate::summary::ColKind,
    pub class: ColumnClass,
    pub features: Vec<Feature>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub label: String,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureChange {
    pub column: String,
    pub feature: Feature,
    pub effect: f64,
    pub p: f64,
    pub q_adj: f64,
    pub persistence: f64,
    pub gradual: bool,
    pub before: Vec<Share>,
    pub after: Vec<Share>,
    /// Template-based description of what changed (no causes).
    pub note: String,
    pub n_before: f64,
    pub n_after: f64,
}

/// What refinement needs to classify a probe sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RefineBasis {
    pub column_index: usize,
    pub feature: Feature,
    /// Pivot category (largest share change) for aggregate classification.
    /// A 64-bit hash: serialized as a string, because JavaScript numbers are
    /// exact only to 2^53 (the desktop UI sends reports back for export).
    #[serde(with = "crate::serde_u64")]
    pub category: u64,
    pub share_before: f64,
    pub share_after: f64,
    /// Categories seen only before (none after, ≥ 1% before) and only after.
    #[serde(with = "crate::serde_u64::vec")]
    pub before_only: Vec<u64>,
    #[serde(with = "crate::serde_u64::vec")]
    pub after_only: Vec<u64>,
    /// Fraction of non-null rows carrying a before-only / after-only category.
    pub before_only_rate: f64,
    pub after_only_rate: f64,
    /// Non-null rows behind the rates (for a lower confidence bound).
    pub rows_before: f64,
    pub rows_after: f64,
}

impl RefineBasis {
    /// Lower ~97.5% bound of an evidence rate (normal approximation).
    pub fn rate_lb(rate: f64, rows: f64) -> f64 {
        if rows <= 0.0 {
            return 0.0;
        }
        (rate - 2.0 * (rate * (1.0 - rate) / rows).sqrt()).max(0.0)
    }
    /// Larger is better: exclusive evidence first, then the pivot's share change.
    pub fn strength(&self) -> f64 {
        let excl = self.before_only_rate.min(1.0) + self.after_only_rate.min(1.0);
        excl * 10.0 + (self.share_after - self.share_before).abs()
    }
}

fn nonnull_rows(windows: &[WindowSummary], col: usize, from: usize, to: usize) -> f64 {
    windows[from.min(windows.len())..to.min(windows.len())]
        .iter()
        .map(|w| f64::from(w.columns[col].n.saturating_sub(w.columns[col].nulls)))
        .sum()
}

fn basis_for(a: &Accepted, windows: &[WindowSummary], k: usize) -> Option<RefineBasis> {
    let (cat, sb, sa) = a.change.pivot?;
    let c = &a.change;
    let tb = total(&c.before);
    let ta = total(&c.after);
    let rows_b = nonnull_rows(windows, a.col, c.first.saturating_sub(k), c.first);
    let rows_a = nonnull_rows(windows, a.col, c.last + 1, c.last + 1 + k);
    let mut before_only = Vec::new();
    let mut after_only = Vec::new();
    let (mut rb, mut ra) = (0.0, 0.0);
    for (key, n) in &c.before {
        if *key != crate::summary::OTHER && *n / tb >= 0.01 && !c.after.contains_key(key) {
            before_only.push(*key);
            rb += n;
        }
    }
    for (key, n) in &c.after {
        if *key != crate::summary::OTHER && *n / ta >= 0.01 && !c.before.contains_key(key) {
            after_only.push(*key);
            ra += n;
        }
    }
    // Key-occurrence features can count several categories per row: cap at 1.
    let rate = |x: f64, rows: f64| if rows > 0.0 { (x / rows).min(1.0) } else { 0.0 };
    Some(RefineBasis {
        column_index: a.col,
        feature: a.feature,
        category: cat,
        share_before: sb,
        share_after: sa,
        before_only,
        after_only,
        before_only_rate: rate(rb, rows_b),
        after_only_rate: rate(ra, rows_a),
        rows_before: rows_b,
        rows_after: rows_a,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Boundary {
    pub id: String,
    /// Window indices: first window at least partly after, last window at least partly before.
    pub first_window: usize,
    pub last_window: usize,
    /// Axis interval known to contain the boundary.
    pub lo: i64,
    pub hi: i64,
    pub lo_label: String,
    pub hi_label: String,
    pub gradual: bool,
    pub refined: bool,
    pub refine_queries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine_note: Option<String>,
    pub confidence: f64,
    pub band: Band,
    pub columns: Vec<String>,
    pub changes: Vec<FeatureChange>,
    pub basis: Option<RefineBasis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FossilOut {
    pub window: usize,
    pub lo: i64,
    pub hi: i64,
    pub lo_label: String,
    pub hi_label: String,
    pub columns: Vec<String>,
    pub features: Vec<Feature>,
    pub effect: f64,
    pub q_adj: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableEras {
    pub table: String,
    pub axis: Option<Axis>,
    pub skipped: Option<String>,
    pub windows: Vec<WindowInfo>,
    pub columns: Vec<ColumnInfo>,
    pub boundaries: Vec<Boundary>,
    pub fossils: Vec<FossilOut>,
    /// Windows planned from `pg_stats` histogram bounds (as fresh as the last ANALYZE).
    pub plan_from_stats: bool,
    pub sampled_rows: u64,
    pub notes: Vec<String>,
}

impl TableEras {
    pub fn skipped(table: &str, axis: Option<Axis>, reason: impl Into<String>) -> Self {
        Self {
            table: table.to_owned(),
            axis,
            skipped: Some(reason.into()),
            windows: Vec::new(),
            columns: Vec::new(),
            boundaries: Vec::new(),
            fossils: Vec::new(),
            plan_from_stats: false,
            sampled_rows: 0,
            notes: Vec::new(),
        }
    }
}

/// Weights of the confidence heuristic (published, fixed per release).
pub const CONF_WEIGHTS: (f64, f64, f64, f64) = (0.35, 0.25, 0.15, 0.25);

/// `eras-design.md` §2. A heuristic score, not a probability.
pub fn confidence(
    effect: f64,
    persistence: f64,
    n_side: f64,
    q_adj: f64,
    gradual: bool,
    stale_stats: bool,
) -> f64 {
    let (w1, w2, w3, w4) = CONF_WEIGHTS;
    let s_eff = 1.0 - (-effect / 0.2).exp();
    let s_n = (n_side / 400.0).min(1.0);
    let mut c = w1 * s_eff + w2 * persistence + w3 * s_n + w4 * (1.0 - q_adj.min(1.0));
    if gradual {
        c -= 0.1;
    }
    if stale_stats {
        c -= 0.05;
    }
    c.clamp(0.0, 1.0)
}

fn shares(c: &Counts, f: Feature, labels: &Labels, n: usize) -> Vec<Share> {
    let t = total(c);
    if t <= 0.0 {
        return Vec::new();
    }
    let mut v: Vec<(u64, f64)> = c.iter().map(|(k, x)| (*k, *x / t)).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.into_iter()
        .take(n)
        .map(|(k, s)| Share {
            label: labels.get(f, k),
            share: s,
        })
        .collect()
}

fn share_of(c: &Counts, k: u64) -> f64 {
    let t = total(c);
    if t > 0.0 {
        c.get(&k).copied().unwrap_or(0.0) / t
    } else {
        0.0
    }
}

fn weighted_median_bin(c: &Counts) -> Option<f64> {
    let mut bins: Vec<(i64, f64)> = c
        .iter()
        .filter_map(|(k, v)| magnitude_bin(*k).map(|b| (b, *v)))
        .collect();
    bins.sort_by_key(|b| b.0);
    let t: f64 = bins.iter().map(|b| b.1).sum();
    let mut acc = 0.0;
    for (b, v) in bins {
        acc += v;
        if acc >= t / 2.0 {
            return Some(b as f64);
        }
    }
    None
}

fn appeared(
    before: &Counts,
    after: &Counts,
    f: Feature,
    labels: &Labels,
) -> (Vec<String>, Vec<String>) {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for k in after.keys() {
        if share_of(after, *k) >= 0.05 && share_of(before, *k) < 0.01 {
            added.push(labels.get(f, *k));
        }
    }
    for k in before.keys() {
        if share_of(before, *k) >= 0.05 && share_of(after, *k) < 0.01 {
            removed.push(labels.get(f, *k));
        }
    }
    added.truncate(8);
    removed.truncate(8);
    (added, removed)
}

/// Fixed-template note for a feature change.
pub fn note(f: Feature, before: &Counts, after: &Counts, labels: &Labels) -> String {
    match f {
        Feature::Nulls => format!(
            "null rate {:.2} → {:.2}",
            share_of(before, 1),
            share_of(after, 1)
        ),
        Feature::Whitespace => format!(
            "values with extra whitespace {:.1}% → {:.1}%",
            100.0 * share_of(before, 1),
            100.0 * share_of(after, 1)
        ),
        Feature::Encoding => format!(
            "non-ASCII values {:.1}% → {:.1}%",
            100.0 * share_of(before, 1),
            100.0 * share_of(after, 1)
        ),
        Feature::Magnitude => match (weighted_median_bin(before), weighted_median_bin(after)) {
            (Some(a), Some(b)) => {
                let d = b - a;
                let tag = if (d + 2.0).abs() < 0.5 {
                    " (÷100 scale shift candidate, e.g. cents → units)"
                } else if (d - 2.0).abs() < 0.5 {
                    " (×100 scale shift candidate, e.g. units → cents)"
                } else if (d.abs() - 3.0).abs() < 0.5 {
                    " (×1000 scale shift candidate)"
                } else {
                    ""
                };
                format!("typical magnitude 10^{a} → 10^{b}{tag}")
            }
            _ => "numeric magnitude distribution changed".into(),
        },
        Feature::Values | Feature::Shapes | Feature::JsonKeys => {
            let (added, removed) = appeared(before, after, f, labels);
            let what = match f {
                Feature::Values => "values",
                Feature::Shapes => "shapes",
                _ => "keys",
            };
            match (added.is_empty(), removed.is_empty()) {
                (true, true) => format!("{what}: proportions changed"),
                (false, true) => format!("{what} appearing: {}", added.join(", ")),
                (true, false) => format!("{what} disappearing: {}", removed.join(", ")),
                (false, false) => format!(
                    "{what} appearing: {}; disappearing: {}",
                    added.join(", "),
                    removed.join(", ")
                ),
            }
        }
    }
}

struct Accepted {
    col: usize,
    feature: Feature,
    change: Change,
    q_adj: f64,
}

/// Analyse one table from its window summaries. Refinement runs later (`refine`).
pub fn analyze(
    table: &str,
    axis: &Axis,
    specs: &[ColumnSpec],
    windows: &[WindowSummary],
    params: &DetectParams,
    plan_from_stats: bool,
) -> TableEras {
    let mut labels = Labels::default();
    let mut columns = Vec::new();
    let mut cand: Vec<(usize, Feature, Change)> = Vec::new();
    // Every split position and fossil position tested counts toward BH's m.
    let mut tests_total = 0usize;
    let mut foss: Vec<(usize, Feature, Fossil)> = Vec::new();

    for (ci, spec) in specs.iter().enumerate() {
        let class = features::classify(spec.kind, windows, ci);
        let feats = features_for(spec.kind, class, features::shapes_diverse(windows, ci));
        for &f in &feats {
            let series: Vec<Counts> = windows
                .iter()
                .map(|w| counts(f, &w.columns[ci], &mut labels))
                .collect();
            let k = params.k;
            if series.len() > 2 * k {
                tests_total += 2 * (series.len() - 2 * k) + 1;
            }
            let ch = changes(&series, params);
            let excl: Vec<(usize, usize)> = ch
                .iter()
                .map(|c| (c.first.min(c.last), c.first.max(c.last)))
                .collect();
            for fo in fossils(&series, params, &excl) {
                foss.push((ci, f, fo));
            }
            for c in ch {
                cand.push((ci, f, c));
            }
        }
        columns.push(ColumnInfo {
            name: spec.name.clone(),
            kind: spec.kind,
            class,
            features: feats,
        });
    }

    // Benjamini–Hochberg over every boundary and fossil test in the table.
    let pvals: Vec<f64> = cand
        .iter()
        .map(|c| c.2.p)
        .chain(foss.iter().map(|f| f.2.p))
        .collect();
    let adj = bh_adjust_m(&pvals, tests_total.max(pvals.len()));
    let mut accepted: Vec<Accepted> = Vec::new();
    for (i, (col, feature, change)) in cand.into_iter().enumerate() {
        if adj[i] <= params.q {
            accepted.push(Accepted {
                col,
                feature,
                change,
                q_adj: adj[i],
            });
        }
    }
    let n_cand = pvals.len() - foss.len();
    let fossils_kept: Vec<(usize, Feature, Fossil, f64)> = foss
        .into_iter()
        .enumerate()
        .filter_map(|(i, (c, f, fo))| {
            let q = adj[n_cand + i];
            (q <= params.q).then_some((c, f, fo, q))
        })
        .collect();

    // Merge column changes whose centres are within k windows.
    accepted.sort_by(|a, b| a.change.centre().total_cmp(&b.change.centre()));
    let mut groups: Vec<Vec<Accepted>> = Vec::new();
    for a in accepted {
        match groups.last_mut() {
            Some(g) if a.change.centre() - g[0].change.centre() <= params.k as f64 => g.push(a),
            _ => groups.push(vec![a]),
        }
    }

    let w = windows.len();
    let mut boundaries = Vec::new();
    for (bi, g) in groups.into_iter().enumerate() {
        let first = g.iter().map(|a| a.change.first).min().unwrap_or(0);
        let last = g.iter().map(|a| a.change.last).max().unwrap_or(0);
        let gradual = g.iter().any(|a| a.change.gradual);
        let lo_w = g
            .iter()
            .map(|a| a.change.first.min(a.change.last))
            .min()
            .unwrap_or(0);
        let hi_w = g
            .iter()
            .map(|a| a.change.first.max(a.change.last))
            .max()
            .unwrap_or(0);
        let lo = windows[lo_w.min(w - 1)].lo;
        let hi = windows[hi_w.min(w - 1)].hi;
        let best = g
            .iter()
            .max_by(|a, b| a.change.effect.total_cmp(&b.change.effect))
            .map(|a| (a.change.effect, a.change.persistence, a.q_adj));
        let (effect, persistence, q_min) = best.unwrap_or((0.0, 0.0, 1.0));
        let q_min = g.iter().map(|a| a.q_adj).fold(q_min, f64::min);
        let n_side = g
            .iter()
            .map(|a| total(&a.change.before).min(total(&a.change.after)))
            .fold(0.0, f64::max);
        let conf = confidence(effect, persistence, n_side, q_min, gradual, plan_from_stats);
        let mut cols: Vec<String> = g.iter().map(|a| specs[a.col].name.clone()).collect();
        cols.sort();
        cols.dedup();
        // Refinement uses the change with the clearest pivot category.
        let basis = g
            .iter()
            .filter_map(|a| basis_for(a, windows, params.k))
            .max_by(|x, y| x.strength().total_cmp(&y.strength()));
        let changes = g
            .iter()
            .map(|a| FeatureChange {
                column: specs[a.col].name.clone(),
                feature: a.feature,
                effect: a.change.effect,
                p: a.change.p,
                q_adj: a.q_adj,
                persistence: a.change.persistence,
                gradual: a.change.gradual,
                before: shares(&a.change.before, a.feature, &labels, 6),
                after: shares(&a.change.after, a.feature, &labels, 6),
                note: note(a.feature, &a.change.before, &a.change.after, &labels),
                n_before: total(&a.change.before),
                n_after: total(&a.change.after),
            })
            .collect();
        boundaries.push(Boundary {
            id: format!("B{}", bi + 1),
            first_window: first,
            last_window: last,
            lo,
            hi,
            lo_label: axis::label(axis.kind, lo),
            hi_label: axis::label(axis.kind, hi),
            gradual,
            refined: false,
            refine_queries: 0,
            refine_note: None,
            confidence: conf,
            band: strata_core::Confidence::clamped(conf).band(),
            columns: cols,
            changes,
            basis,
        });
    }

    // Fossils: one entry per window, merged across columns/features.
    let mut fossils_out: Vec<FossilOut> = Vec::new();
    for (c, f, fo, q) in fossils_kept {
        let win = &windows[fo.window];
        match fossils_out.iter_mut().find(|x| x.window == fo.window) {
            Some(x) => {
                if !x.columns.contains(&specs[c].name) {
                    x.columns.push(specs[c].name.clone());
                }
                if !x.features.contains(&f) {
                    x.features.push(f);
                }
                x.effect = x.effect.max(fo.effect);
                x.q_adj = x.q_adj.min(q);
            }
            None => fossils_out.push(FossilOut {
                window: fo.window,
                lo: win.lo,
                hi: win.hi,
                lo_label: axis::label(axis.kind, win.lo),
                hi_label: axis::label(axis.kind, win.hi),
                columns: vec![specs[c].name.clone()],
                features: vec![f],
                effect: fo.effect,
                q_adj: q,
            }),
        }
    }
    fossils_out.sort_by_key(|f| f.window);
    fossils_out.truncate(200);

    TableEras {
        table: table.to_owned(),
        axis: Some(axis.clone()),
        skipped: None,
        windows: windows
            .iter()
            .map(|w| WindowInfo {
                lo: w.lo,
                hi: w.hi,
                rows: w.rows,
            })
            .collect(),
        columns,
        boundaries,
        fossils: fossils_out,
        plan_from_stats,
        sampled_rows: windows.iter().map(|w| u64::from(w.rows)).sum(),
        notes: Vec::new(),
    }
}
