//! EXPLAIN-based cost guard: refuse queries the planner expects to be expensive.
//! `EXPLAIN` without `ANALYZE` plans the query but never executes it.

use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::postgres::PgRow;

use crate::ConnectorError;
use crate::query::GuardedQuery;
use crate::session::ReadOnlyTxn;

/// The planner's estimate for a statement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanEstimate {
    pub node_type: String,
    pub total_cost: f64,
    pub plan_rows: f64,
}

/// Thresholds above which a query is refused unless the user raises them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CostPolicy {
    /// Planner cost units (≈ sequential page reads with default settings).
    pub max_total_cost: f64,
    pub max_plan_rows: f64,
}

impl Default for CostPolicy {
    fn default() -> Self {
        // 1e6 cost units is roughly a sequential scan of ~8 GB with default page costs.
        Self {
            max_total_cost: 1_000_000.0,
            max_plan_rows: 10_000_000.0,
        }
    }
}

impl CostPolicy {
    pub fn check(&self, est: &PlanEstimate) -> Result<(), ConnectorError> {
        if est.total_cost > self.max_total_cost {
            return Err(ConnectorError::CostGuard {
                reason: format!(
                    "estimated cost {:.0} exceeds limit {:.0} (top node: {})",
                    est.total_cost, self.max_total_cost, est.node_type
                ),
            });
        }
        if est.plan_rows > self.max_plan_rows {
            return Err(ConnectorError::CostGuard {
                reason: format!(
                    "estimated rows {:.0} exceed limit {:.0}",
                    est.plan_rows, self.max_plan_rows
                ),
            });
        }
        Ok(())
    }
}

/// Parse the output of `EXPLAIN (FORMAT JSON)`.
pub fn parse_explain_json(v: &serde_json::Value) -> Result<PlanEstimate, ConnectorError> {
    let plan = v
        .get(0)
        .and_then(|o| o.get("Plan"))
        .ok_or_else(|| ConnectorError::Decode("EXPLAIN JSON has no [0].Plan".into()))?;
    let num = |k: &str| {
        plan.get(k)
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| ConnectorError::Decode(format!("EXPLAIN JSON missing {k}")))
    };
    Ok(PlanEstimate {
        node_type: plan
            .get("Node Type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?")
            .to_owned(),
        total_cost: num("Total Cost")?,
        plan_rows: num("Plan Rows")?,
    })
}

/// Ask the planner for an estimate (never executes the query).
pub async fn estimate(
    txn: &mut ReadOnlyTxn,
    q: &GuardedQuery,
) -> Result<PlanEstimate, ConnectorError> {
    let row = txn.fetch_one(&q.explain()?).await?;
    let v: serde_json::Value = row
        .try_get(0)
        .map_err(|e| ConnectorError::Decode(e.to_string()))?;
    parse_explain_json(&v)
}

/// Estimate first, refuse if over policy, otherwise run.
pub async fn fetch_all_checked(
    txn: &mut ReadOnlyTxn,
    q: &GuardedQuery,
    policy: &CostPolicy,
) -> Result<Vec<PgRow>, ConnectorError> {
    let est = estimate(txn, q).await?;
    policy.check(&est)?;
    txn.fetch_all(q).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_explain_json() {
        let v: serde_json::Value = serde_json::from_str(
            r#"[{"Plan": {"Node Type": "Seq Scan", "Relation Name": "t", "Startup Cost": 0.0,
                 "Total Cost": 12345.5, "Plan Rows": 1000000, "Plan Width": 8}}]"#,
        )
        .expect("json");
        let e = parse_explain_json(&v).expect("parse");
        assert_eq!(e.node_type, "Seq Scan");
        assert_eq!(e.total_cost, 12345.5);
        assert_eq!(e.plan_rows, 1_000_000.0);
    }

    #[test]
    fn malformed_explain_is_an_error() {
        assert!(parse_explain_json(&serde_json::json!({})).is_err());
        assert!(parse_explain_json(&serde_json::json!([{"Plan": {}}])).is_err());
    }

    #[test]
    fn policy_refuses_expensive_plans() {
        let p = CostPolicy::default();
        let cheap = PlanEstimate {
            node_type: "Index Scan".into(),
            total_cost: 10.0,
            plan_rows: 5.0,
        };
        assert!(p.check(&cheap).is_ok());
        let costly = PlanEstimate {
            total_cost: 2e6,
            ..cheap.clone()
        };
        assert!(matches!(
            p.check(&costly),
            Err(ConnectorError::CostGuard { .. })
        ));
        let many = PlanEstimate {
            plan_rows: 2e7,
            ..cheap
        };
        assert!(matches!(
            p.check(&many),
            Err(ConnectorError::CostGuard { .. })
        ));
    }
}
