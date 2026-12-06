//! Small, dependency-free statistics: G-test with chi-square p-values, PSI,
//! Jensen–Shannon distance, Benjamini–Hochberg.

use std::collections::BTreeMap;

/// Sparse category counts.
pub type Counts = BTreeMap<u64, f64>;

pub fn total(c: &Counts) -> f64 {
    c.values().sum()
}

pub fn add_into(dst: &mut Counts, src: &Counts) {
    for (k, v) in src {
        *dst.entry(*k).or_default() += v;
    }
}

/// ln Γ(x) (Lanczos, g = 7, n = 9); accurate to ~1e-13 for x > 0.
fn ln_gamma(x: f64) -> f64 {
    const G: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        let pi = std::f64::consts::PI;
        return (pi / (pi * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = G[0];
    let t = x + 7.5;
    for (i, g) in G.iter().enumerate().skip(1) {
        a += g / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Regularized upper incomplete gamma Q(s, x) = Γ(s, x) / Γ(s).
pub fn gamma_q(s: f64, x: f64) -> f64 {
    if x <= 0.0 || s <= 0.0 {
        return 1.0;
    }
    let gln = ln_gamma(s);
    if x < s + 1.0 {
        // Series for P, then Q = 1 − P.
        let mut sum = 1.0 / s;
        let mut del = sum;
        let mut ap = s;
        for _ in 0..1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-15 {
                break;
            }
        }
        (1.0 - sum * (-x + s * x.ln() - gln).exp()).clamp(0.0, 1.0)
    } else {
        // Continued fraction (Lentz).
        let tiny = 1e-300;
        let mut b = x + 1.0 - s;
        let mut c = 1.0 / tiny;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..1000 {
            let an = -(i as f64) * (i as f64 - s);
            b += 2.0;
            d = an * d + b;
            if d.abs() < tiny {
                d = tiny;
            }
            c = b + an / c;
            if c.abs() < tiny {
                c = tiny;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-15 {
                break;
            }
        }
        ((-x + s * x.ln() - gln).exp() * h).clamp(0.0, 1.0)
    }
}

/// Chi-square survival function.
pub fn chi2_sf(stat: f64, df: f64) -> f64 {
    gamma_q(df / 2.0, stat / 2.0)
}

/// Merge categories whose combined count is below `min_count` into one bucket,
/// returning aligned vectors for the two samples.
fn aligned(a: &Counts, b: &Counts, min_count: f64) -> (Vec<f64>, Vec<f64>) {
    let mut keys: Vec<u64> = a.keys().chain(b.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let (mut va, mut vb) = (Vec::new(), Vec::new());
    let (mut ra, mut rb) = (0.0, 0.0);
    for k in keys {
        let x = a.get(&k).copied().unwrap_or(0.0);
        let y = b.get(&k).copied().unwrap_or(0.0);
        if x + y >= min_count {
            va.push(x);
            vb.push(y);
        } else {
            ra += x;
            rb += y;
        }
    }
    if ra + rb > 0.0 {
        va.push(ra);
        vb.push(rb);
    }
    (va, vb)
}

/// G-test of homogeneity (2 × K). Returns `(G, df, p)`.
pub fn g_test(a: &Counts, b: &Counts) -> (f64, f64, f64) {
    let (va, vb) = aligned(a, b, 10.0);
    let na: f64 = va.iter().sum();
    let nb: f64 = vb.iter().sum();
    let n = na + nb;
    if va.len() < 2 || na <= 0.0 || nb <= 0.0 {
        return (0.0, 0.0, 1.0);
    }
    let mut g = 0.0;
    for (x, y) in va.iter().zip(&vb) {
        let col = x + y;
        for (o, rowt) in [(*x, na), (*y, nb)] {
            if o > 0.0 {
                let e = rowt * col / n;
                g += o * (o / e).ln();
            }
        }
    }
    let g = 2.0 * g;
    let df = (va.len() - 1) as f64;
    (g, df, chi2_sf(g, df))
}

fn probs(v: &[f64], smoothing: f64) -> Vec<f64> {
    let k = v.len() as f64;
    let n: f64 = v.iter().sum();
    v.iter()
        .map(|x| (x + smoothing) / (n + smoothing * k))
        .collect()
}

/// Population stability index between two samples, with additive smoothing.
/// Categories with fewer than 1% of the combined rows are merged.
pub fn psi(a: &Counts, b: &Counts) -> f64 {
    let n = total(a) + total(b);
    let (va, vb) = aligned(a, b, (n * 0.01).max(2.0));
    if va.len() < 2 {
        return 0.0;
    }
    let pa = probs(&va, 0.5);
    let pb = probs(&vb, 0.5);
    pa.iter()
        .zip(&pb)
        .map(|(p, q)| (q - p) * (q / p).ln())
        .sum::<f64>()
        .max(0.0)
}

/// Jensen–Shannon distance (sqrt of the divergence, base 2), in `[0, 1]`.
pub fn js_distance(a: &Counts, b: &Counts) -> f64 {
    let (va, vb) = aligned(a, b, 0.0);
    let (na, nb): (f64, f64) = (va.iter().sum(), vb.iter().sum());
    if na <= 0.0 || nb <= 0.0 {
        return 0.0;
    }
    let mut d = 0.0;
    for (x, y) in va.iter().zip(&vb) {
        let p = x / na;
        let q = y / nb;
        let m = 0.5 * (p + q);
        if p > 0.0 {
            d += 0.5 * p * (p / m).log2();
        }
        if q > 0.0 {
            d += 0.5 * q * (q / m).log2();
        }
    }
    d.max(0.0).sqrt().min(1.0)
}

/// Benjamini–Hochberg adjusted p-values (same order as the input).
pub fn bh_adjust(p: &[f64]) -> Vec<f64> {
    bh_adjust_m(p, p.len())
}

/// Benjamini–Hochberg where `p` holds only the tests that reached the
/// candidate stage and `m ≥ p.len()` is the number of tests performed (the
/// rest are treated as p = 1, which is conservative).
pub fn bh_adjust_m(p: &[f64], m: usize) -> Vec<f64> {
    let m = m.max(p.len());
    let mut idx: Vec<usize> = (0..p.len()).collect();
    idx.sort_by(|&a, &b| p[a].total_cmp(&p[b]));
    let mut adj = vec![1.0; p.len()];
    let mut running = 1.0f64;
    for (rank, &i) in idx.iter().enumerate().rev() {
        let v = (p[i] * m as f64 / (rank + 1) as f64).min(1.0);
        running = running.min(v);
        adj[i] = running;
    }
    adj
}

pub fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

pub fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let pos = (q.clamp(0.0, 1.0) * (v.len() - 1) as f64).round() as usize;
    v[pos]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(pairs: &[(u64, f64)]) -> Counts {
        pairs.iter().copied().collect()
    }

    #[test]
    fn chi2_reference_values() {
        // Reference: scipy.stats.chi2.sf
        assert!((chi2_sf(3.841_458_820_694_124, 1.0) - 0.05).abs() < 1e-9);
        assert!((chi2_sf(11.070_497_693_516_351, 5.0) - 0.05).abs() < 1e-9);
        assert!((chi2_sf(0.5, 3.0) - 0.918_891_411_654_676).abs() < 1e-9);
        assert!(chi2_sf(500.0, 2.0) < 1e-100);
        assert_eq!(chi2_sf(0.0, 4.0), 1.0);
    }

    #[test]
    fn g_test_and_psi_behave() {
        let a = c(&[(1, 500.0), (2, 500.0)]);
        let same = c(&[(1, 490.0), (2, 510.0)]);
        let diff = c(&[(1, 100.0), (2, 900.0)]);
        assert!(g_test(&a, &same).2 > 0.3);
        assert!(g_test(&a, &diff).2 < 1e-50);
        assert!(psi(&a, &same) < 0.01);
        assert!(psi(&a, &diff) > 0.5);
        assert!(js_distance(&a, &a) < 1e-12);
        assert!(js_distance(&c(&[(1, 10.0)]), &c(&[(2, 10.0)])) > 0.99);
    }

    #[test]
    fn bh_matches_reference() {
        // R: p.adjust(c(0.01,0.04,0.03,0.005), "BH") = 0.02 0.04 0.04 0.02
        let a = bh_adjust(&[0.01, 0.04, 0.03, 0.005]);
        for (x, y) in a.iter().zip([0.02, 0.04, 0.04, 0.02]) {
            assert!((x - y).abs() < 1e-12, "{a:?}");
        }
    }
}
