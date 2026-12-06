//! Cross-table faults (`eras-design.md` §3): boundaries on time axes in
//! different tables that fall within a tolerance of each other.
//!
//! Chance model: with `n_j` boundaries in table `j` over its extent `T_j`, the
//! probability that table `j` has a boundary inside an interval of length `L`
//! is `p_j = 1 − exp(−n_j · L / T_j)`. For a cluster we use
//! `P = Σ_a n_a · Π_{j≠a} p_j` over the cluster's tables (any table can be the
//! anchor), with `L` = the cluster's observed span plus one hour on each side.
//! Clusters with `P > 0.05` are reported as weak co-occurrences, not faults.

use serde::{Deserialize, Serialize};

use crate::axis::format_micros;
use crate::table::TableEras;

const HOUR_US: i64 = 3_600_000_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaultMember {
    pub table: String,
    pub boundary: String,
    pub lo: i64,
    pub hi: i64,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fault {
    pub id: String,
    pub lo: i64,
    pub hi: i64,
    pub lo_label: String,
    pub hi_label: String,
    pub tables: Vec<String>,
    pub members: Vec<FaultMember>,
    /// Probability of this much co-occurrence by chance under the model above.
    pub chance: f64,
    /// `false` = weak co-occurrence (chance > 0.05).
    pub is_fault: bool,
    pub confidence: f64,
}

/// Default tolerance: 1% of the shared extent, at least one hour.
pub fn default_tolerance(extent_us: i64) -> i64 {
    (extent_us / 100).max(HOUR_US)
}

pub fn find(tables: &[TableEras], tolerance_us: Option<i64>) -> Vec<Fault> {
    struct Item {
        table: usize,
        boundary: String,
        lo: i64,
        hi: i64,
        columns: Vec<String>,
    }
    let mut items = Vec::new();
    let mut extents: Vec<Option<(i64, i64, usize)>> = vec![None; tables.len()];
    for (ti, t) in tables.iter().enumerate() {
        let Some(axis) = &t.axis else { continue };
        if !axis.kind.is_time() || t.windows.is_empty() {
            continue;
        }
        let lo = t.windows.first().map_or(0, |w| w.lo);
        let hi = t.windows.last().map_or(0, |w| w.hi);
        extents[ti] = Some((lo, hi, t.boundaries.len()));
        for b in &t.boundaries {
            items.push(Item {
                table: ti,
                boundary: b.id.clone(),
                lo: b.lo,
                hi: b.hi,
                columns: b.columns.clone(),
            });
        }
    }
    let (Some(gmin), Some(gmax)) = (
        extents.iter().flatten().map(|e| e.0).min(),
        extents.iter().flatten().map(|e| e.1).max(),
    ) else {
        return Vec::new();
    };
    let tau = tolerance_us.unwrap_or_else(|| default_tolerance(gmax - gmin));

    items.sort_by_key(|i| i.lo);
    let mut clusters: Vec<Vec<Item>> = Vec::new();
    for it in items {
        match clusters.last_mut() {
            Some(c)
                if it.lo
                    <= c.iter()
                        .map(|x| x.hi)
                        .max()
                        .unwrap_or(i64::MIN)
                        .saturating_add(tau) =>
            {
                c.push(it)
            }
            _ => clusters.push(vec![it]),
        }
    }

    let mut out = Vec::new();
    for c in clusters {
        let mut tabs: Vec<usize> = c.iter().map(|i| i.table).collect();
        tabs.sort_unstable();
        tabs.dedup();
        if tabs.len() < 2 {
            continue;
        }
        let lo = c.iter().map(|i| i.lo).min().unwrap_or(0);
        let hi = c.iter().map(|i| i.hi).max().unwrap_or(0);
        let l = (hi - lo) as f64 + 2.0 * HOUR_US as f64;
        let p_of = |t: usize| {
            extents[t].map_or(1.0, |(a, b, n)| {
                let span = ((b - a) as f64).max(1.0);
                1.0 - (-(n as f64) * l / span).exp()
            })
        };
        let mut chance = 0.0;
        for &a in &tabs {
            let n_a = extents[a].map_or(0, |e| e.2) as f64;
            let prod: f64 = tabs.iter().filter(|&&j| j != a).map(|&j| p_of(j)).product();
            chance += n_a * prod;
        }
        let chance = chance.min(1.0);
        out.push(Fault {
            id: format!("F{}", out.len() + 1),
            lo,
            hi,
            lo_label: format_micros(lo),
            hi_label: format_micros(hi),
            tables: tabs.iter().map(|&t| tables[t].table.clone()).collect(),
            members: c
                .into_iter()
                .map(|i| FaultMember {
                    table: tables[i.table].table.clone(),
                    boundary: i.boundary,
                    lo: i.lo,
                    hi: i.hi,
                    columns: i.columns,
                })
                .collect(),
            chance,
            is_fault: chance <= 0.05,
            confidence: (1.0 - chance).clamp(0.0, 1.0),
        });
    }
    out
}
