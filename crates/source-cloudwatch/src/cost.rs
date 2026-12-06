//! Logs Insights cost estimate, shown BEFORE a query runs.
//!
//! Insights bills per GB of log data scanned. CloudWatch only reports
//! `storedBytes` (compressed storage) for a group, not the uncompressed size
//! Insights scans, and not how the bytes spread over time. So the estimate is
//! deliberately a range with stated assumptions, and the actual bytes scanned
//! are reported after the query from `GetQueryResults` statistics.

use serde::{Deserialize, Serialize};
use stratadb_evidence_sources::{CostEstimate, CostKind, TimeRange};

use crate::LogGroupInfo;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InsightsPricing {
    /// USD per GB scanned. Default is the commonly published us-east-1 rate; verify for your region.
    pub usd_per_gb: f64,
    /// Assumed uncompressed:compressed ratio range for converting storedBytes.
    pub compression_low: f64,
    pub compression_high: f64,
}

impl Default for InsightsPricing {
    fn default() -> Self {
        Self {
            usd_per_gb: 0.005,
            compression_low: 1.0,
            compression_high: 10.0,
        }
    }
}

const GB: f64 = 1_000_000_000.0;

pub fn estimate_insights_cost(
    groups: &[LogGroupInfo],
    range: TimeRange,
    now_ms: i64,
    p: InsightsPricing,
) -> CostEstimate {
    let mut stored_in_range = 0.0f64;
    let mut unknown = 0usize;
    for g in groups {
        let Some(stored) = g.stored_bytes else {
            unknown += 1;
            continue;
        };
        // Data present spans from max(created, now - retention) to now; assume it is uniform over that span.
        let retention_start = g.retention_days.map(|d| now_ms - i64::from(d) * 86_400_000);
        let data_start = match (g.created_ms, retention_start) {
            (Some(c), Some(r)) => c.max(r),
            (Some(c), None) => c,
            (None, Some(r)) => r,
            (None, None) => range.start_ms,
        };
        let span = (now_ms - data_start).max(1) as f64;
        let overlap = (range.end_ms.min(now_ms) - range.start_ms.max(data_start)).max(0) as f64;
        stored_in_range += stored as f64 * (overlap / span).min(1.0);
    }
    let low = stored_in_range * p.compression_low;
    let high = stored_in_range * p.compression_high;
    let mut note = format!(
        "Rough range. Based on storedBytes (compressed) spread evenly over each group's lifetime/retention, \
         times an assumed {}–{}x decompression, at ${}/GB scanned (verify the price for your region). \
         The actual bytes scanned are shown after the query.",
        p.compression_low, p.compression_high, p.usd_per_gb
    );
    if unknown > 0 {
        note.push_str(&format!(
            " {unknown} group(s) report no size and are not included."
        ));
    }
    CostEstimate {
        kind: CostKind::Rough,
        bytes: Some(high as u64),
        usd_low: Some(low / GB * p.usd_per_gb),
        usd_high: Some(high / GB * p.usd_per_gb),
        note,
    }
}

/// FilterLogEvents has no per-GB scan charge (it is rate-limited instead).
pub fn filter_events_cost_note() -> CostEstimate {
    CostEstimate {
        kind: CostKind::NoScanCharge,
        bytes: None,
        usd_low: None,
        usd_high: None,
        note: "FilterLogEvents is not billed per GB scanned; it is rate-limited per account and region. \
               Check AWS pricing for your account if in doubt."
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proportional_to_time_overlap() {
        let day = 86_400_000;
        let now = 100 * day;
        let g = LogGroupInfo {
            name: "/app".into(),
            arn: None,
            retention_days: Some(30),
            stored_bytes: Some(30 * 1_000_000_000), // 30 GB over 30 days
            created_ms: Some(0),
            class: None,
        };
        let r = TimeRange {
            start_ms: now - day,
            end_ms: now,
        };
        let e = estimate_insights_cost(&[g], r, now, InsightsPricing::default());
        // ~1 GB in range → $0.005 low, $0.05 high
        assert!((e.usd_low.unwrap_or(0.0) - 0.005).abs() < 1e-6);
        assert!((e.usd_high.unwrap_or(0.0) - 0.05).abs() < 1e-6);
        assert_eq!(e.kind, CostKind::Rough);
    }

    #[test]
    fn unknown_sizes_are_called_out() {
        let g = LogGroupInfo {
            name: "/x".into(),
            arn: None,
            retention_days: None,
            stored_bytes: None,
            created_ms: None,
            class: None,
        };
        let e = estimate_insights_cost(
            &[g],
            TimeRange {
                start_ms: 0,
                end_ms: 1,
            },
            1,
            InsightsPricing::default(),
        );
        assert!(e.note.contains("1 group(s) report no size"));
    }
}
