//! Change-point detection on one feature series (`eras-design.md` §1).
//!
//! For every split `t`, the `k` windows before and after are aggregated and
//! compared (PSI as effect size, G-test for a p-value). Local maxima above the
//! minimum effect become candidates. Each candidate is then:
//! - **widened** into a transition range if windows around it hold a mixture
//!   of the two conventions (gradual change), using the share of the most
//!   changed category;
//! - **checked for persistence**: each of the `k` windows on either side must
//!   individually be closer to its own side (one miss allowed for k ≥ 3).
//!
//! Single windows that differ from agreeing neighbours become fossils.

use serde::{Deserialize, Serialize};

use crate::stats::{Counts, add_into, g_test, js_distance, psi, total};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Conservative,
    Balanced,
    Sensitive,
}

impl Sensitivity {
    pub const ALL: [Sensitivity; 3] = [
        Sensitivity::Conservative,
        Sensitivity::Balanced,
        Sensitivity::Sensitive,
    ];
}

/// Detector parameters. Defaults follow the sensitivity table in `eras-design.md` §1.4.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DetectParams {
    pub sensitivity: Sensitivity,
    /// FDR target for Benjamini–Hochberg.
    pub q: f64,
    /// Persistence: windows required on each side.
    pub k: usize,
    /// Minimum PSI between the two sides.
    pub min_effect: f64,
    /// A fossil window must differ by `fossil_factor × min_effect`.
    pub fossil_factor: f64,
    /// Longest transition (in windows) still reported as one gradual boundary.
    pub max_transition: usize,
}

impl DetectParams {
    pub fn for_sensitivity(s: Sensitivity) -> Self {
        let (q, k, min_effect) = match s {
            Sensitivity::Conservative => (0.01, 4, 0.25),
            Sensitivity::Balanced => (0.05, 3, 0.2),
            Sensitivity::Sensitive => (0.1, 2, 0.1),
        };
        Self {
            sensitivity: s,
            q,
            k,
            min_effect,
            fossil_factor: 2.0,
            max_transition: 48,
        }
    }
}

impl Default for DetectParams {
    fn default() -> Self {
        Self::for_sensitivity(Sensitivity::Conservative)
    }
}

/// A change point on one series, in window indices.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// First window that is at least partly "after".
    pub first: usize,
    /// Last window that is at least partly "before". For an abrupt change
    /// `last + 1 == first` or the two coincide (one mixed window).
    pub last: usize,
    pub gradual: bool,
    pub effect: f64,
    pub p: f64,
    /// Fraction of the 2k side windows that agreed with their side.
    pub persistence: f64,
    pub before: Counts,
    pub after: Counts,
    /// The category whose share moved most, with its share before and after.
    pub pivot: Option<(u64, f64, f64)>,
}

impl Change {
    /// Centre in window units (used to merge across columns).
    pub fn centre(&self) -> f64 {
        (self.first as f64 + self.last as f64 + 1.0) / 2.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fossil {
    pub window: usize,
    pub effect: f64,
    pub p: f64,
    pub window_counts: Counts,
    pub neighbours: Counts,
}

fn sum(series: &[Counts], from: usize, to: usize) -> Counts {
    let mut out = Counts::new();
    for c in &series[from.min(series.len())..to.min(series.len())] {
        add_into(&mut out, c);
    }
    out
}

fn share(c: &Counts, key: u64) -> Option<f64> {
    let n = total(c);
    (n > 0.0).then(|| c.get(&key).copied().unwrap_or(0.0) / n)
}

/// Category with the largest share difference between two samples.
pub fn pivot(a: &Counts, b: &Counts) -> Option<(u64, f64, f64)> {
    let mut best: Option<(u64, f64, f64)> = None;
    for k in a.keys().chain(b.keys()) {
        let (pa, pb) = (share(a, *k)?, share(b, *k)?);
        if best.is_none_or(|(_, x, y)| (pb - pa).abs() > (y - x).abs()) {
            best = Some((*k, pa, pb));
        }
    }
    best
}

/// Effect profile: PSI between the k windows before and after each split.
pub fn profile(series: &[Counts], k: usize) -> Vec<f64> {
    let w = series.len();
    let mut out = vec![0.0; w];
    if w < 2 * k || k == 0 {
        return out;
    }
    for (t, o) in out.iter_mut().enumerate().take(w - k + 1).skip(k) {
        *o = psi(&sum(series, t - k, t), &sum(series, t, t + k));
    }
    out
}

/// Widen a split into a transition range using the pivot category's share.
fn transition(
    series: &[Counts],
    t: usize,
    k: usize,
    max_len: usize,
) -> (usize, usize, Option<(u64, f64, f64)>) {
    let w = series.len();
    let mut first = t;
    let mut last = t - 1;
    let mut piv = pivot(&sum(series, t - k, t), &sum(series, t, t + k));
    for _ in 0..3 {
        let Some((cat, _, _)) = piv else { break };
        let before = sum(series, first.saturating_sub(k), first);
        let after = sum(series, last + 1, (last + 1 + k).min(w));
        let (Some(sb), Some(sa)) = (share(&before, cat), share(&after, cat)) else {
            break;
        };
        let diff = sa - sb;
        // Too noisy to judge mixtures: keep the abrupt split.
        let n_per = total(&before) / k as f64;
        let p = 0.5 * (sa + sb);
        let se = (p * (1.0 - p) / n_per.max(1.0)).sqrt();
        if diff.abs() < 1e-9 || se / diff.abs() > 0.2 {
            break;
        }
        let alpha = |i: usize| share(&series[i], cat).map(|s| (s - sb) / diff);
        // Walk left over windows that already hold part of the "after" convention.
        let (mut f, mut misses) = (t, 0);
        let mut i = t;
        while i > 0 && t - i < max_len {
            i -= 1;
            match alpha(i) {
                Some(a) if a > 0.25 => {
                    f = i;
                    misses = 0;
                }
                _ => {
                    misses += 1;
                    if misses > 1 {
                        break;
                    }
                }
            }
        }
        // Walk right over windows that still hold part of the "before" convention.
        let (mut l, mut misses) = (t - 1, 0);
        let mut i = t - 1;
        while i + 1 < w && i + 1 - t < max_len {
            i += 1;
            match alpha(i) {
                Some(a) if a < 0.75 => {
                    l = i;
                    misses = 0;
                }
                _ => {
                    misses += 1;
                    if misses > 1 {
                        break;
                    }
                }
            }
        }
        if (f, l) == (first, last) {
            break;
        }
        first = f;
        last = l;
        piv = pivot(
            &sum(series, first.saturating_sub(k), first),
            &sum(series, last + 1, (last + 1 + k).min(w)),
        );
    }
    (first, last, piv)
}

/// Candidate change points on one series (before multiple-testing control).
pub fn changes(series: &[Counts], p: &DetectParams) -> Vec<Change> {
    let k = p.k;
    let w = series.len();
    if w < 2 * k + 1 || k == 0 {
        return Vec::new();
    }
    let prof = profile(series, k);
    let mut peaks: Vec<usize> = (k..=w - k)
        .filter(|&t| {
            let e = prof[t];
            e >= p.min_effect
                && (t.saturating_sub(k)..=(t + k).min(w - 1))
                    .all(|u| prof[u] < e || (prof[u] == e && u >= t))
        })
        .collect();
    peaks.sort_by(|a, b| prof[*b].total_cmp(&prof[*a]));

    let mut out: Vec<Change> = Vec::new();
    for t in peaks {
        let (first, last, piv) = transition(series, t, k, p.max_transition);
        // Mixed windows: first..=last overlap; `last + 1 >= first` always holds.
        let gradual = last + 1 >= first + 3;
        let b_from = first.checked_sub(k);
        let a_to = last + 1 + k;
        let Some(b_from) = b_from else { continue };
        if a_to > w {
            continue;
        }
        let before = sum(series, b_from, first);
        let after = sum(series, last + 1, a_to);
        let effect = psi(&before, &after);
        if effect < p.min_effect {
            continue;
        }
        let mut agree = 0usize;
        for w in &series[b_from..first] {
            if js_distance(w, &before) <= js_distance(w, &after) {
                agree += 1;
            }
        }
        for w in &series[last + 1..a_to] {
            if js_distance(w, &after) <= js_distance(w, &before) {
                agree += 1;
            }
        }
        let need = if k >= 3 { 2 * k - 1 } else { 2 * k };
        if agree < need {
            continue;
        }
        let pv = g_test(&before, &after).2;
        let c = Change {
            first,
            last,
            gradual,
            effect,
            p: pv,
            persistence: agree as f64 / (2 * k) as f64,
            before,
            after,
            pivot: piv,
        };
        // Keep the stronger of overlapping candidates.
        let overlaps = out.iter().any(|o| {
            let (lo1, hi1) = (o.first.min(o.last + 1), o.first.max(o.last + 1));
            let (lo2, hi2) = (c.first.min(c.last + 1), c.first.max(c.last + 1));
            lo2 <= hi1 + k && lo1 <= hi2 + k
        });
        if !overlaps {
            out.push(c);
        }
    }
    out.sort_by_key(|c| c.first);
    merge_ramps(series, out, p)
}

/// Spearman rank correlation between window index and share.
fn trend(series: &[Counts], from: usize, to: usize, cat: u64) -> Option<f64> {
    let ys: Vec<f64> = (from..to).filter_map(|i| share(&series[i], cat)).collect();
    let n = ys.len();
    if n < 3 {
        return None;
    }
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|a, b| ys[*a].total_cmp(&ys[*b]));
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
    Some(1.0 - 6.0 * d2 / (nf * (nf * nf - 1.0)))
}

/// Two neighbouring changes that move the same category the same way, with a
/// monotone trend between them, are the two ends of one gradual change.
fn merge_ramps(series: &[Counts], changes: Vec<Change>, p: &DetectParams) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::with_capacity(changes.len());
    for c in changes {
        let merged = out.last().and_then(|prev| {
            let (cat, b0, a0) = prev.pivot?;
            let (b1, a1) = (share(&c.before, cat)?, share(&c.after, cat)?);
            let same_dir = (a0 - b0).signum() == (a1 - b1).signum();
            let span = c.last + 1 - prev.first.min(prev.last + 1);
            let rho = trend(series, prev.last + 1, c.first.max(prev.last + 2), cat)?;
            let rho = rho * (a0 - b0).signum();
            (same_dir && span <= p.max_transition && rho >= 0.6).then(|| {
                let effect = psi(&prev.before, &c.after);
                Change {
                    first: prev.first,
                    last: c.last,
                    gradual: true,
                    effect,
                    p: g_test(&prev.before, &c.after).2,
                    persistence: prev.persistence.min(c.persistence),
                    before: prev.before.clone(),
                    after: c.after.clone(),
                    pivot: pivot(&prev.before, &c.after),
                }
            })
        });
        match merged {
            Some(m) => {
                out.pop();
                out.push(m);
            }
            None => out.push(c),
        }
    }
    out
}

/// Fossils: windows that differ from neighbours which agree with each other.
pub fn fossils(series: &[Counts], p: &DetectParams, exclude: &[(usize, usize)]) -> Vec<Fossil> {
    let k = p.k;
    let w = series.len();
    let mut out = Vec::new();
    if w < 2 * k + 1 {
        return out;
    }
    for t in k..w - k {
        if exclude.iter().any(|&(a, b)| t + 1 >= a && t <= b + 1) {
            continue;
        }
        let win = &series[t];
        if total(win) < 20.0 {
            continue;
        }
        let left = sum(series, t - k, t);
        let right = sum(series, t + 1, t + 1 + k);
        if psi(&left, &right) >= p.min_effect {
            continue;
        }
        let mut neigh = left;
        add_into(&mut neigh, &right);
        let effect = psi(win, &neigh);
        if effect < p.fossil_factor * p.min_effect {
            continue;
        }
        out.push(Fossil {
            window: t,
            effect,
            p: g_test(win, &neigh).2,
            window_counts: win.clone(),
            neighbours: neigh,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random counts around a two-category share.
    fn series(w: usize, n: f64, share_at: impl Fn(usize) -> f64) -> Vec<Counts> {
        let mut x: u64 = 0x9E37_79B9;
        (0..w)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let noise = ((x % 1000) as f64 / 1000.0 - 0.5) * 0.04;
                let s = (share_at(i) + noise).clamp(0.0, 1.0);
                [(1u64, (n * s).round()), (2u64, (n * (1.0 - s)).round())]
                    .into_iter()
                    .collect()
            })
            .collect()
    }

    #[test]
    fn finds_an_abrupt_change_once() {
        let s = series(100, 150.0, |i| if i < 60 { 0.1 } else { 0.8 });
        let c = changes(&s, &DetectParams::default());
        assert_eq!(c.len(), 1, "{c:?}");
        assert!(!c[0].gradual);
        assert!((59..=60).contains(&c[0].first), "{:?}", c[0]);
        assert!(c[0].p < 1e-20);
    }

    #[test]
    fn stable_series_has_no_change_or_fossil() {
        let s = series(200, 150.0, |_| 0.3);
        for sens in Sensitivity::ALL {
            let p = DetectParams::for_sensitivity(sens);
            assert!(changes(&s, &p).is_empty(), "{sens:?}");
            assert!(fossils(&s, &p, &[]).is_empty(), "{sens:?}");
        }
    }

    #[test]
    fn gradual_change_is_one_wide_boundary() {
        let s = series(120, 300.0, |i| {
            if i < 50 {
                0.0
            } else if i < 70 {
                (i - 50) as f64 / 20.0
            } else {
                1.0
            }
        });
        let c = changes(&s, &DetectParams::default());
        assert_eq!(c.len(), 1, "{c:?}");
        assert!(c[0].gradual, "{:?}", (c[0].first, c[0].last));
        assert!(
            c[0].first <= 53 && c[0].last >= 66,
            "{:?}",
            (c[0].first, c[0].last)
        );
    }

    #[test]
    fn short_blip_is_a_fossil_not_a_boundary() {
        let s = series(100, 150.0, |i| if i == 40 { 0.9 } else { 0.1 });
        let p = DetectParams::default();
        assert!(changes(&s, &p).is_empty());
        let f = fossils(&s, &p, &[]);
        assert_eq!(f.iter().map(|f| f.window).collect::<Vec<_>>(), vec![40]);
    }

    #[test]
    fn two_changes_in_one_series() {
        let s = series(150, 150.0, |i| {
            if i < 50 {
                0.1
            } else if i < 100 {
                0.5
            } else {
                0.9
            }
        });
        let c = changes(&s, &DetectParams::default());
        assert_eq!(c.len(), 2, "{c:?}");
    }
}
