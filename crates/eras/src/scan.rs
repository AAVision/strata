//! Scan driver: window plan → sampled summaries → analysis → refinement.
//!
//! The same code runs against PostgreSQL ([`crate::pg`]) and against in-memory
//! fixture tables ([`crate::mem`]), through [`TableSource`].

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::ErasError;
use crate::axis::{self, Axis};
use crate::detect::DetectParams;
use crate::features::{Labels, counts};
use crate::hash::ValueHasher;
use crate::stats::total;
use crate::summary::{ColumnSpec, Row, summarize_column, summarize_window};
use crate::table::{Boundary, RefineBasis, TableEras, analyze};

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Window bounds: `bounds[i]..bounds[i+1]` is window `i` (lo inclusive, hi exclusive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub bounds: Vec<i64>,
    pub from_stats: bool,
    pub notes: Vec<String>,
}

/// Where sampled rows come from.
pub trait TableSource: Send {
    fn specs(&self) -> &[ColumnSpec];
    /// Planner/row-count estimate, used to cap the window count.
    fn row_estimate(&self) -> Option<f64> {
        None
    }
    /// Plan about `target` windows over the axis.
    fn plan(&mut self, target: usize) -> BoxFut<'_, Result<Plan, ErasError>>;
    /// The first `n` rows with `lo <= axis < hi`, in axis order.
    fn sample(&mut self, lo: i64, hi: i64, n: usize) -> BoxFut<'_, Result<Vec<Row>, ErasError>>;
    /// [`TableSource::sample`] for many ranges at once: element `i` holds the
    /// rows of `ranges[i]`, exactly as `sample` would return them. Sources
    /// with a per-call cost (a database round trip) override this to fetch
    /// all ranges in one call.
    fn sample_many<'a>(
        &'a mut self,
        ranges: &'a [(i64, i64)],
        n: usize,
    ) -> BoxFut<'a, Result<Vec<Vec<Row>>, ErasError>> {
        Box::pin(async move {
            let mut out = Vec::with_capacity(ranges.len());
            for &(lo, hi) in ranges {
                out.push(self.sample(lo, hi, n).await?);
            }
            Ok(out)
        })
    }
}

/// Sub-ranges fetched per batched call (32 windows × 8 sub-ranges by default).
pub const RANGES_PER_BATCH: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanOptions {
    pub target_windows: usize,
    /// Fewer windows for small tables: `min(target, rows / min_rows_per_window)`, at least 16.
    pub min_rows_per_window: usize,
    /// Sub-ranges per window (`m`), each contributing `rows_per_window / m` rows.
    pub sub_ranges: usize,
    pub rows_per_window: usize,
    pub params: DetectParams,
    pub max_refine_queries: u32,
    pub refine_rows: usize,
    /// Keep transient value labels for display (never persisted).
    pub keep_labels: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            target_windows: 256,
            min_rows_per_window: 100,
            sub_ranges: 8,
            rows_per_window: 256,
            params: DetectParams::default(),
            max_refine_queries: 8,
            refine_rows: 48,
            keep_labels: false,
        }
    }
}

/// Hard caps (docs/limits.md).
pub const MAX_WINDOWS: usize = 2000;
pub const MAX_ROWS_PER_WINDOW: usize = 4096;
pub const MAX_COLUMNS: usize = 64;
pub const MAX_REFINE_ROWS: usize = 512;

/// Progress callback: (windows done, windows total).
pub type Progress<'a> = &'a (dyn Fn(usize, usize) + Send + Sync);

/// Split `[lo, hi)` into `m` equal sub-ranges.
pub fn sub_ranges(lo: i64, hi: i64, m: usize) -> Vec<(i64, i64)> {
    let m = m.max(1) as i128;
    let (l, h) = (i128::from(lo), i128::from(hi));
    let span = (h - l).max(1);
    (0..m)
        .map(|i| {
            let a = l + span * i / m;
            let b = l + span * (i + 1) / m;
            (a as i64, b as i64)
        })
        .filter(|(a, b)| b > a)
        .collect()
}

pub async fn scan_table(
    table: &str,
    axis: &Axis,
    src: &mut dyn TableSource,
    opts: &ScanOptions,
    hasher: &ValueHasher,
    cancel: Option<Arc<AtomicBool>>,
    progress: Option<Progress<'_>>,
) -> Result<TableEras, ErasError> {
    let specs: Vec<ColumnSpec> = src.specs().to_vec();
    let mut target = opts.target_windows.clamp(1, MAX_WINDOWS);
    if let Some(est) = src.row_estimate().filter(|e| *e > 0.0) {
        let by_rows = (est / opts.min_rows_per_window.max(1) as f64) as usize;
        target = target.min(by_rows.max(16));
    }
    let plan = src.plan(target).await?;
    if plan.bounds.len() < 2 {
        let mut t = TableEras::skipped(
            table,
            Some(axis.clone()),
            "the table has no rows on the axis",
        );
        t.notes = plan.notes;
        return Ok(t);
    }
    let rows_per = opts.rows_per_window.clamp(1, MAX_ROWS_PER_WINDOW);
    let per_sub = rows_per.div_ceil(opts.sub_ranges.max(1));
    let n_windows = plan.bounds.len() - 1;
    let mut summaries = Vec::with_capacity(n_windows);
    // Windows are sampled in batches: every sub-range of up to
    // RANGES_PER_BATCH / sub_ranges windows in one `sample_many` call (one
    // database round trip instead of one per sub-range). Same rows, same order.
    let windows: Vec<(i64, i64)> = plan.bounds.windows(2).map(|p| (p[0], p[1])).collect();
    let per_window_subs: Vec<Vec<(i64, i64)>> = windows
        .iter()
        .map(|&(lo, hi)| sub_ranges(lo, hi, opts.sub_ranges))
        .collect();
    let windows_per_batch = (RANGES_PER_BATCH / opts.sub_ranges.max(1)).max(1);
    let mut done = 0;
    for chunk in (0..n_windows).collect::<Vec<_>>().chunks(windows_per_batch) {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(ErasError::Cancelled);
        }
        let ranges: Vec<(i64, i64)> = chunk
            .iter()
            .flat_map(|&w| per_window_subs[w].iter().copied())
            .collect();
        let mut fetched = src.sample_many(&ranges, per_sub).await?.into_iter();
        for &w in chunk {
            let (lo, hi) = windows[w];
            let mut rows: Vec<Row> = Vec::with_capacity(rows_per);
            for _ in &per_window_subs[w] {
                rows.extend(fetched.next().unwrap_or_default());
            }
            summaries.push(summarize_window(
                lo,
                hi,
                &specs,
                &rows,
                hasher,
                opts.keep_labels,
            ));
            done += 1;
            if let Some(p) = progress {
                p(done, n_windows);
            }
        }
    }
    let mut t = analyze(
        table,
        axis,
        &specs,
        &summaries,
        &opts.params,
        plan.from_stats,
    );
    t.notes.extend(plan.notes);
    if t.windows.len() < 2 * opts.params.k + 1 {
        t.notes.push(format!(
            "only {} windows: at least {} are needed to detect a boundary at this sensitivity",
            t.windows.len(),
            2 * opts.params.k + 1
        ));
    }
    for b in &mut t.boundaries {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(ErasError::Cancelled);
        }
        refine(b, axis, &specs, src, opts, hasher).await?;
    }
    Ok(t)
}

#[derive(Debug)]
enum Side {
    /// Exclusive "before" evidence up to this axis value, none "after": the
    /// boundary is past it.
    BeforeUntil(i64),
    /// No usable evidence in the probe.
    NoInfo,
    /// Exclusive "after" evidence from this axis value: the boundary precedes it.
    AfterFrom(i64),
    /// Aggregate share says mostly "before": only `mid` is known to be before.
    MostlyBefore,
    /// Aggregate share says mostly "after".
    MostlyAfter,
    /// Both conventions' evidence interleaved.
    Mixed,
    /// Aggregate share in between, or no evidence: the boundary may lie inside the probe span.
    Straddle,
    /// The probe crossed the boundary: (last before, first after).
    Crossing(i64, i64),
}

/// Categories of one row for the basis feature; `None` when the feature says
/// nothing about this row (e.g. a NULL for a shape or value feature).
fn row_cats(
    spec: &ColumnSpec,
    basis: &RefineBasis,
    v: Option<String>,
    hasher: &ValueHasher,
) -> Option<Vec<u64>> {
    let s = summarize_column(spec.kind, std::iter::once(v), hasher, false);
    let mut l = Labels::default();
    let c = counts(basis.feature, &s, &mut l);
    (!c.is_empty()).then(|| c.keys().copied().collect())
}

/// Rows needed so that a probe with no exclusive evidence is unlikely (< 0.1%)
/// to come from the side where evidence has at least `rate` per row.
fn rows_for_absence(rate: f64) -> usize {
    if rate <= 0.0 {
        return usize::MAX;
    }
    if rate >= 1.0 {
        return 1;
    }
    ((0.001f64).ln() / (1.0 - rate).ln()).ceil() as usize
}

fn classify(rows: &[Row], spec: &ColumnSpec, basis: &RefineBasis, hasher: &ValueHasher) -> Side {
    let col = basis.column_index;
    let has_excl = !basis.before_only.is_empty() || !basis.after_only.is_empty();
    if has_excl {
        // Evidence rows: (axis, is_after). Rows with only shared categories are neutral.
        let mut ev: Vec<(i64, bool)> = Vec::new();
        let mut defined = 0usize;
        let (mut first_defined, mut last_defined) = (None, None);
        for r in rows {
            let Some(cats) = row_cats(spec, basis, r.values.get(col).cloned().flatten(), hasher)
            else {
                continue;
            };
            defined += 1;
            first_defined.get_or_insert(r.axis);
            last_defined = Some(r.axis);
            let a = cats.iter().any(|c| basis.after_only.contains(c));
            let b = cats.iter().any(|c| basis.before_only.contains(c));
            if a != b {
                ev.push((r.axis, a));
            }
        }
        let n_after = ev.iter().filter(|e| e.1).count();
        let n_before = ev.len() - n_after;
        let flips = ev.windows(2).filter(|w| w[0].1 != w[1].1).count();
        // Absence of one side's exclusive evidence over enough rows means the
        // whole probe is on the other side.
        let b_lb = RefineBasis::rate_lb(basis.before_only_rate, basis.rows_before);
        let a_lb = RefineBasis::rate_lb(basis.after_only_rate, basis.rows_after);
        let no_before_possible = !basis.before_only.is_empty() && defined >= rows_for_absence(b_lb);
        let no_after_possible = !basis.after_only.is_empty() && defined >= rows_for_absence(a_lb);
        let first_def = first_defined.unwrap_or(0);
        let last_def = last_defined.unwrap_or(0);
        return match (n_before, n_after) {
            (0, 0) if no_before_possible => Side::AfterFrom(first_def),
            (0, 0) if no_after_possible => Side::BeforeUntil(last_def),
            (0, 0) => Side::NoInfo,
            (_, 0) => {
                let last_b = ev.last().map_or(0, |e| e.0);
                Side::BeforeUntil(if no_after_possible {
                    last_def.max(last_b)
                } else {
                    last_b
                })
            }
            (0, _) => {
                let first_a = ev.first().map_or(0, |e| e.0);
                Side::AfterFrom(if no_before_possible {
                    first_def.min(first_a)
                } else {
                    first_a
                })
            }
            _ if flips == 1 && !ev[0].1 => {
                let i = ev.iter().position(|e| e.1).unwrap_or(0);
                Side::Crossing(ev[i - 1].0, ev[i].0)
            }
            _ => Side::Mixed,
        };
    }
    let s = summarize_column(
        spec.kind,
        rows.iter().map(|r| r.values.get(col).cloned().flatten()),
        hasher,
        false,
    );
    let mut l = Labels::default();
    let c = counts(basis.feature, &s, &mut l);
    let t = total(&c);
    let (sb, sa) = (basis.share_before, basis.share_after);
    if t <= 0.0 || (sa - sb).abs() < 1e-9 {
        return Side::Straddle;
    }
    let share = c.get(&basis.category).copied().unwrap_or(0.0) / t;
    let alpha = (share - sb) / (sa - sb);
    if alpha <= 0.25 {
        Side::MostlyBefore
    } else if alpha >= 0.75 {
        Side::MostlyAfter
    } else {
        Side::Straddle
    }
}

/// Bisect an abrupt boundary's interval with small targeted samples (`eras-design.md` §1.6).
pub async fn refine(
    b: &mut Boundary,
    axis: &Axis,
    specs: &[ColumnSpec],
    src: &mut dyn TableSource,
    opts: &ScanOptions,
    hasher: &ValueHasher,
) -> Result<(), ErasError> {
    if b.gradual {
        return Ok(());
    }
    let Some(basis) = b.basis.clone() else {
        return Ok(());
    };
    let Some(spec) = specs.get(basis.column_index) else {
        return Ok(());
    };
    let min_width: i64 = if axis.kind.is_time() { 1_000_000 } else { 1 };
    // Probe size: enough rows that the aggregate share lands on the right side
    // of the 25%/75% thresholds with z ≈ 2.5. Separable features classify
    // rows individually and need only `refine_rows`.
    let (sb, sa) = (basis.share_before, basis.share_after);
    let separable = !basis.before_only.is_empty() || !basis.after_only.is_empty();
    let probe_rows = if separable {
        // Enough rows to conclude from absence of the stronger side's evidence.
        let lb = RefineBasis::rate_lb(basis.after_only_rate, basis.rows_after).max(
            RefineBasis::rate_lb(basis.before_only_rate, basis.rows_before),
        );
        rows_for_absence(lb).clamp(opts.refine_rows, MAX_REFINE_ROWS)
    } else {
        let pm = 0.5 * (sa + sb);
        let margin = 0.25 * (sa - sb).abs();
        let need = (6.25 * pm * (1.0 - pm) / (margin * margin).max(1e-12)).ceil() as usize;
        if need > MAX_REFINE_ROWS {
            b.refine_note = Some(format!(
                "not refined: the signal is too weak to classify a probe of {MAX_REFINE_ROWS} rows reliably (would need about {need})"
            ));
            return Ok(());
        }
        need.max(opts.refine_rows)
    };
    let (mut lo, mut hi) = (b.lo, b.hi);
    let mut queries = 0;
    while queries < opts.max_refine_queries && hi - lo > min_width {
        let mid = lo + (hi - lo) / 2;
        let rows = src.sample(mid, hi, probe_rows).await?;
        queries += 1;
        if rows.len() < 8 || (!separable && rows.len() < probe_rows) {
            if queries == 1 && !separable {
                b.refine_note = Some(format!(
                    "not refined: the interval holds fewer than the {probe_rows} rows needed to classify a probe reliably"
                ));
            }
            break;
        }
        let side = classify(&rows, spec, &basis, hasher);
        match side {
            Side::BeforeUntil(x) => {
                if x <= lo {
                    break;
                }
                lo = x;
            }
            Side::NoInfo => break,
            Side::AfterFrom(x) => {
                if x >= hi {
                    break;
                }
                hi = x;
            }
            Side::MostlyBefore => lo = mid,
            // Most of the probe is "after": the boundary precedes its middle row.
            Side::MostlyAfter => hi = rows.get(rows.len() / 2).map_or(mid, |r| r.axis).max(mid),
            Side::Crossing(a, z) => {
                lo = a.max(lo);
                hi = z.min(hi);
                break;
            }
            Side::Straddle => {
                let first = rows.first().map_or(mid, |r| r.axis);
                let last = rows.last().map_or(hi, |r| r.axis);
                if (first.max(lo), last.min(hi)) == (lo, hi) {
                    break;
                }
                lo = first.max(lo);
                hi = last.min(hi);
            }
            Side::Mixed => {
                b.notes_mixed();
                break;
            }
        }
    }
    b.refine_queries = queries;
    if (lo, hi) != (b.lo, b.hi) {
        b.refined = true;
        b.lo = lo;
        b.hi = hi.max(lo);
        b.lo_label = axis::label(axis.kind, b.lo);
        b.hi_label = axis::label(axis.kind, b.hi);
    }
    Ok(())
}

impl Boundary {
    /// A probe found both conventions interleaved: the boundary is not narrowed
    /// further and is reported as gradual (with the confidence penalty).
    fn notes_mixed(&mut self) {
        if !self.gradual {
            self.gradual = true;
            self.confidence = (self.confidence - 0.1).max(0.0);
            self.band = strata_core::Confidence::clamped(self.confidence).band();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_ranges_cover_window() {
        let s = sub_ranges(0, 100, 8);
        assert_eq!(s.first().map(|x| x.0), Some(0));
        assert_eq!(s.last().map(|x| x.1), Some(100));
        assert!(s.windows(2).all(|w| w[0].1 == w[1].0));
        assert_eq!(sub_ranges(0, 3, 8).len(), 3);
    }
}
