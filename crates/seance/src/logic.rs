//! Pure decision rules (`seance-design.md` §3–4), testable without a database.

use serde::{Deserialize, Serialize};

/// How far a row's xmin can be trusted for transaction-mate claims.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum XminClass {
    /// Older than the table's frozen horizon: the 32-bit XID may have been reused.
    HorizonOld,
    /// Shared by most of the probed neighbourhood: COPY, restore or backfill signature.
    BulkLoaded,
    /// Very few distinct xmins in the neighbourhood: table rewrite/restore possible.
    RewrittenPossible,
    Usable,
}

impl XminClass {
    pub fn mates_allowed(self) -> bool {
        matches!(self, XminClass::Usable | XminClass::RewrittenPossible)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reliability {
    pub class: XminClass,
    pub reason: String,
    pub row_xmin_age: Option<i64>,
    pub table_frozen_age: Option<i64>,
    pub neighbours: usize,
    pub neighbours_same_xmin: usize,
    pub neighbours_distinct_xmin: usize,
}

/// Classify a row's xmin from its age, the table's frozen age and the xmins of
/// up to ~200 PK neighbours.
pub fn classify_xmin(
    row_xmin: &str,
    row_age: Option<i64>,
    frozen_age: Option<i64>,
    neighbours: &[String],
) -> Reliability {
    let same = neighbours.iter().filter(|x| x.as_str() == row_xmin).count();
    let mut distinct: Vec<&String> = neighbours.iter().collect();
    distinct.sort();
    distinct.dedup();
    let base = |class, reason: String| Reliability {
        class,
        reason,
        row_xmin_age: row_age,
        table_frozen_age: frozen_age,
        neighbours: neighbours.len(),
        neighbours_same_xmin: same,
        neighbours_distinct_xmin: distinct.len(),
    };
    if let (Some(a), Some(f)) = (row_age, frozen_age)
        && a > f
    {
        return base(
            XminClass::HorizonOld,
            format!(
                "age(xmin) {a} exceeds the table's frozen age {f}: the tuple is frozen and its XID may have been reused"
            ),
        );
    }
    if neighbours.len() >= 20 && same as f64 >= 0.9 * neighbours.len() as f64 {
        return base(
            XminClass::BulkLoaded,
            format!(
                "{same} of {} PK neighbours share this xmin (bulk write signature: COPY, restore or backfill)",
                neighbours.len()
            ),
        );
    }
    if neighbours.len() >= 50 && distinct.len() <= 3 {
        return base(
            XminClass::RewrittenPossible,
            format!(
                "only {} distinct xmins among {} PK neighbours (rewrite or restore possible)",
                distinct.len(),
                neighbours.len()
            ),
        );
    }
    base(
        XminClass::Usable,
        "no horizon, bulk or rewrite signature in the probed neighbourhood".into(),
    )
}

/// Wilson score interval lower bound (z = 1.96).
pub fn wilson_lower(successes: usize, n: usize) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let z = 1.96f64;
    let n_f = n as f64;
    let p = successes as f64 / n_f;
    let denom = 1.0 + z * z / n_f;
    let centre = p + z * z / (2.0 * n_f);
    let margin = z * ((p * (1.0 - p) + z * z / (4.0 * n_f)) / n_f).sqrt();
    ((centre - margin) / denom).max(0.0)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiblingCheck {
    pub child_table: String,
    pub peers: usize,
    pub peers_with_child: usize,
    pub rate: f64,
    pub wilson_lower: f64,
    /// This row has at least one child row there.
    pub row_has_child: bool,
    /// "Expected sibling missing" (§4): peers have it at LB ≥ 0.95 and this row lacks it.
    pub suspicious: bool,
    pub reason: String,
}

pub const MIN_PEERS: usize = 50;

pub fn sibling_check(
    child_table: &str,
    row_has_child: bool,
    peers: usize,
    peers_with_child: usize,
) -> SiblingCheck {
    let rate = if peers > 0 {
        peers_with_child as f64 / peers as f64
    } else {
        0.0
    };
    let lb = wilson_lower(peers_with_child, peers);
    let (suspicious, reason) = if peers < MIN_PEERS {
        (
            false,
            format!("only {peers} peers (< {MIN_PEERS}): no claim"),
        )
    } else if row_has_child {
        (false, "this row has child rows here".into())
    } else if lb >= 0.95 {
        (
            true,
            format!(
                "{peers_with_child}/{peers} peers have child rows (Wilson lower bound {lb:.3} ≥ 0.95); this row has none"
            ),
        )
    } else {
        (
            false,
            format!(
                "peer rate {rate:.2} (lower bound {lb:.3}) is below 0.95: missing children are common here"
            ),
        )
    };
    SiblingCheck {
        child_table: child_table.to_owned(),
        peers,
        peers_with_child,
        rate,
        wilson_lower: lb,
        row_has_child,
        suspicious,
        reason,
    }
}

/// How a row relates to one era boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EraMembership {
    pub table: String,
    pub boundary: String,
    pub lo_label: String,
    pub hi_label: String,
    /// `before`, `after` or `inside` (within the boundary's interval).
    pub side: String,
    pub column: Option<String>,
    /// `follows_before`, `follows_after`, `violates_before`, `violates_after`, `neutral` or `unknown`.
    pub convention: String,
    pub note: String,
}

/// Which side of a boundary interval an axis value is on.
pub fn side(axis: i64, lo: i64, hi: i64) -> &'static str {
    if axis < lo {
        "before"
    } else if axis > hi {
        "after"
    } else {
        "inside"
    }
}

/// Combine side and category evidence: a row after the boundary carrying a
/// before-only category "violates" the after convention (and vice versa).
pub fn convention(side: &str, in_before_only: bool, in_after_only: bool) -> &'static str {
    match (side, in_before_only, in_after_only) {
        (_, false, false) => "neutral",
        ("before", true, false) => "follows_before",
        ("after", false, true) => "follows_after",
        ("after", true, false) => "violates_after",
        ("before", false, true) => "violates_before",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmin_classes() {
        let n: Vec<String> = (0..100).map(|i| (1000 + i).to_string()).collect();
        assert_eq!(
            classify_xmin("5", Some(10), Some(100), &n).class,
            XminClass::Usable
        );
        assert_eq!(
            classify_xmin("5", Some(200), Some(100), &n).class,
            XminClass::HorizonOld
        );
        let bulk: Vec<String> = (0..100)
            .map(|i| if i < 95 { "7".into() } else { i.to_string() })
            .collect();
        assert_eq!(
            classify_xmin("7", Some(1), Some(100), &bulk).class,
            XminClass::BulkLoaded
        );
        let few: Vec<String> = (0..100).map(|i| (i % 3).to_string()).collect();
        assert_eq!(
            classify_xmin("9", Some(1), Some(100), &few).class,
            XminClass::RewrittenPossible
        );
        assert!(!XminClass::BulkLoaded.mates_allowed());
    }

    #[test]
    fn wilson_reference() {
        // statsmodels proportion_confint(95, 100, method="wilson") lower = 0.88823
        assert!((wilson_lower(95, 100) - 0.888_23).abs() < 1e-4);
        assert!((wilson_lower(500, 500) - 0.992_38).abs() < 1e-4);
        assert_eq!(wilson_lower(0, 0), 0.0);
    }

    #[test]
    fn sibling_rule() {
        assert!(sibling_check("c", false, 500, 500).suspicious);
        assert!(!sibling_check("c", true, 500, 500).suspicious);
        assert!(
            !sibling_check("c", false, 500, 475).suspicious,
            "95% raw is below a 0.95 lower bound"
        );
        assert!(
            !sibling_check("c", false, 40, 40).suspicious,
            "too few peers"
        );
    }

    #[test]
    fn era_rules() {
        assert_eq!(side(5, 10, 20), "before");
        assert_eq!(side(15, 10, 20), "inside");
        assert_eq!(convention("after", true, false), "violates_after");
        assert_eq!(convention("after", false, true), "follows_after");
        assert_eq!(convention("before", false, false), "neutral");
    }
}
