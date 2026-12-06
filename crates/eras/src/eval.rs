//! Evaluation against the fixture generator's `ground_truth.json`
//! (`eras-design.md` §4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::axis::parse_date_micros;
use crate::fault::Fault;
use crate::features::Feature;
use crate::table::TableEras;

/// The subset of a ground-truth defect the evaluation needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TruthDefect {
    pub id: String,
    pub kind: String,
    pub table: String,
    pub columns: Vec<String>,
    pub from: String,
    pub to: String,
    pub shape: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TruthFault {
    pub id: String,
    pub defect_ids: Vec<String>,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Truth {
    pub seed: u64,
    pub size: String,
    pub defects: Vec<TruthDefect>,
    pub faults: Vec<TruthFault>,
    pub control_tables: Vec<String>,
}

/// Defect kinds that are relationship checks, not column-signature changes.
pub const NOT_ERA_KINDS: [&str; 2] = ["partial_write", "orphan_rows"];

pub fn feature_kind(f: Feature) -> &'static str {
    match f {
        Feature::Values => "vocabulary_change",
        Feature::Shapes => "format_change",
        Feature::Nulls => "null_rate_shift",
        Feature::Whitespace => "whitespace_change",
        Feature::Encoding => "format_change",
        Feature::Magnitude => "numeric_scale_shift",
        Feature::JsonKeys => "json_shape_change",
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KindScore {
    pub truths: usize,
    pub found: usize,
    pub predicted_tp: usize,
    pub predicted_fp: usize,
    pub recall: f64,
    pub precision: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefectResult {
    pub id: String,
    pub kind: String,
    pub table: String,
    pub found: bool,
    pub boundary: Option<String>,
    /// Hours between the true start and the middle of the predicted interval.
    pub error_hours: Option<f64>,
    pub predicted_interval_hours: Option<f64>,
    pub gradual_predicted: Option<bool>,
    /// The predicted interval overlaps the true interval (no tolerance).
    pub contains_truth: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FalsePositive {
    pub table: String,
    pub boundary: String,
    pub lo: String,
    pub hi: String,
    pub columns: Vec<String>,
    pub top_feature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalResult {
    pub seed: u64,
    pub sensitivity: String,
    pub predicted: usize,
    pub true_positive_predictions: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
    pub per_kind: BTreeMap<String, KindScore>,
    pub defects: Vec<DefectResult>,
    pub false_positives: Vec<FalsePositive>,
    pub out_of_scope: Vec<String>,
    /// Found defects whose predicted interval overlaps the true interval.
    pub intervals_containing_truth: usize,
    pub localisation_median_hours: Option<f64>,
    pub localisation_p90_hours: Option<f64>,
    pub faults_expected: usize,
    pub faults_found: usize,
    pub spurious_faults: usize,
    pub control_table_boundaries: usize,
}

fn median_window(t: &TableEras) -> i64 {
    let mut w: Vec<i64> = t.windows.iter().map(|w| w.hi - w.lo).collect();
    if w.is_empty() {
        return 0;
    }
    w.sort_unstable();
    w[w.len() / 2]
}

pub fn evaluate(
    truth: &Truth,
    tables: &[TableEras],
    faults: &[Fault],
    sensitivity: &str,
) -> EvalResult {
    let hour = 3_600_000_000f64;
    let mut per_kind: BTreeMap<String, KindScore> = BTreeMap::new();
    let mut defects = Vec::new();
    let mut out_of_scope = Vec::new();
    let mut matched_pred: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut errors = Vec::new();

    for d in &truth.defects {
        if NOT_ERA_KINDS.contains(&d.kind.as_str()) {
            out_of_scope.push(format!(
                "{} ({}, {}): relationship check, not an era signature",
                d.id, d.kind, d.table
            ));
            continue;
        }
        let ks = per_kind.entry(d.kind.clone()).or_default();
        ks.truths += 1;
        let (Some(from), Some(to)) = (parse_date_micros(&d.from), parse_date_micros(&d.to)) else {
            continue;
        };
        let t = tables.iter().find(|t| t.table == d.table);
        let mut best: Option<(&crate::table::Boundary, f64)> = None;
        if let Some(t) = t {
            let delta = median_window(t);
            for b in &t.boundaries {
                let overlaps = b.lo - delta <= to && from <= b.hi + delta;
                let col_ok = b.columns.iter().any(|c| d.columns.contains(c));
                if overlaps && col_ok {
                    let mid = (b.lo as f64 + b.hi as f64) / 2.0;
                    let err = if d.shape == "gradual" {
                        let tm = (from as f64 + to as f64) / 2.0;
                        (mid - tm).abs()
                    } else {
                        (mid - from as f64).abs()
                    };
                    if best.is_none_or(|(_, e)| err < e) {
                        best = Some((b, err));
                    }
                }
            }
        }
        match best {
            Some((b, err)) => {
                ks.found += 1;
                matched_pred.insert((d.table.clone(), b.id.clone()), d.kind.clone());
                if d.shape != "gradual" {
                    errors.push(err / hour);
                }
                defects.push(DefectResult {
                    id: d.id.clone(),
                    kind: d.kind.clone(),
                    table: d.table.clone(),
                    found: true,
                    boundary: Some(b.id.clone()),
                    error_hours: Some(err / hour),
                    predicted_interval_hours: Some((b.hi - b.lo) as f64 / hour),
                    gradual_predicted: Some(b.gradual),
                    contains_truth: Some(b.lo <= to && from <= b.hi),
                });
            }
            None => defects.push(DefectResult {
                id: d.id.clone(),
                kind: d.kind.clone(),
                table: d.table.clone(),
                found: false,
                boundary: None,
                error_hours: None,
                predicted_interval_hours: None,
                gradual_predicted: None,
                contains_truth: None,
            }),
        }
    }

    let mut predicted = 0;
    let mut tp_pred = 0;
    let mut fps = Vec::new();
    let mut control_hits = 0;
    for t in tables {
        for b in &t.boundaries {
            predicted += 1;
            if let Some(kind) = matched_pred.get(&(t.table.clone(), b.id.clone())) {
                tp_pred += 1;
                per_kind.entry(kind.clone()).or_default().predicted_tp += 1;
            } else {
                let top = b
                    .changes
                    .iter()
                    .max_by(|a, z| a.effect.total_cmp(&z.effect))
                    .map(|c| c.feature)
                    .unwrap_or(Feature::Values);
                per_kind
                    .entry(feature_kind(top).to_owned())
                    .or_default()
                    .predicted_fp += 1;
                if truth.control_tables.contains(&t.table) {
                    control_hits += 1;
                }
                fps.push(FalsePositive {
                    table: t.table.clone(),
                    boundary: b.id.clone(),
                    lo: b.lo_label.clone(),
                    hi: b.hi_label.clone(),
                    columns: b.columns.clone(),
                    top_feature: format!("{top:?}"),
                });
            }
        }
    }
    let mut truths_total = 0;
    let mut found_total = 0;
    for ks in per_kind.values_mut() {
        truths_total += ks.truths;
        found_total += ks.found;
        ks.recall = if ks.truths > 0 {
            ks.found as f64 / ks.truths as f64
        } else {
            0.0
        };
        let p = ks.predicted_tp + ks.predicted_fp;
        ks.precision = (p > 0).then(|| ks.predicted_tp as f64 / p as f64);
    }
    let precision = if predicted > 0 {
        tp_pred as f64 / predicted as f64
    } else {
        0.0
    };
    let recall = if truths_total > 0 {
        found_total as f64 / truths_total as f64
    } else {
        0.0
    };
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };

    errors.sort_by(f64::total_cmp);
    let q = |p: f64| {
        (!errors.is_empty()).then(|| errors[((errors.len() - 1) as f64 * p).round() as usize])
    };

    // Faults: a truth fault is found when a predicted fault covers all its tables near its date.
    let mut faults_found = 0;
    let real_faults: Vec<&Fault> = faults.iter().filter(|f| f.is_fault).collect();
    let mut used = vec![false; real_faults.len()];
    for tf in &truth.faults {
        let tables_needed: Vec<&str> = tf
            .defect_ids
            .iter()
            .filter_map(|id| {
                truth
                    .defects
                    .iter()
                    .find(|d| &d.id == id)
                    .map(|d| d.table.as_str())
            })
            .collect();
        let Some(at) = parse_date_micros(&tf.at) else {
            continue;
        };
        let day = 86_400_000_000i64;
        if let Some(i) = real_faults.iter().position(|f| {
            tables_needed
                .iter()
                .all(|t| f.tables.iter().any(|x| x == t))
                && f.lo - day <= at
                && at <= f.hi + day
        }) {
            faults_found += 1;
            used[i] = true;
        }
    }

    let intervals_containing_truth = defects
        .iter()
        .filter(|d| d.contains_truth == Some(true))
        .count();
    EvalResult {
        intervals_containing_truth,
        seed: truth.seed,
        sensitivity: sensitivity.to_owned(),
        predicted,
        true_positive_predictions: tp_pred,
        precision,
        recall,
        f1,
        per_kind,
        defects,
        false_positives: fps,
        out_of_scope,
        localisation_median_hours: q(0.5),
        localisation_p90_hours: q(0.9),
        faults_expected: truth.faults.len(),
        faults_found,
        spurious_faults: used.iter().filter(|u| !**u).count(),
        control_table_boundaries: control_hits,
    }
}

/// Markdown table for docs/performance.
pub fn markdown(results: &[EvalResult]) -> String {
    let mut s = String::new();
    s.push_str("| Seed | Sensitivity | Predicted | Precision | Recall | F1 | Intervals containing truth | Localisation median / p90 (h) | Faults found | Spurious faults | Control-table boundaries |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
    for r in results {
        let loc = match (r.localisation_median_hours, r.localisation_p90_hours) {
            (Some(a), Some(b)) => format!("{a:.1} / {b:.1}"),
            _ => "–".into(),
        };
        let found = r.defects.iter().filter(|d| d.found).count();
        s.push_str(&format!(
            "| {} | {} | {} | {:.2} | {:.2} | {:.2} | {}/{} | {} | {}/{} | {} | {} |\n",
            r.seed,
            r.sensitivity,
            r.predicted,
            r.precision,
            r.recall,
            r.f1,
            r.intervals_containing_truth,
            found,
            loc,
            r.faults_found,
            r.faults_expected,
            r.spurious_faults,
            r.control_table_boundaries
        ));
    }
    s.push_str("\nPer defect kind (recall; precision of predictions attributed to the kind):\n\n| Seed | Sensitivity | Kind | Truths | Found | Recall | Precision |\n|---|---|---|---|---|---|---|\n");
    for r in results {
        for (k, v) in &r.per_kind {
            s.push_str(&format!(
                "| {} | {} | {} | {} | {} | {:.2} | {} |\n",
                r.seed,
                r.sensitivity,
                k,
                v.truths,
                v.found,
                v.recall,
                v.precision.map_or("–".into(), |p| format!("{p:.2}"))
            ));
        }
    }
    s
}
