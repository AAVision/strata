//! In-memory [`TableSource`] for tests and offline evaluation against the
//! fixture generator. Holds rows sorted by axis; sampling mirrors the SQL form
//! (`WHERE axis >= lo AND axis < hi ORDER BY axis LIMIT n`).

use crate::ErasError;
use crate::scan::{BoxFut, Plan, TableSource};
use crate::summary::{ColumnSpec, Row};

#[derive(Debug, Clone)]
pub struct MemTable {
    specs: Vec<ColumnSpec>,
    rows: Vec<Row>,
    /// Number of `sample` calls made (index probes in the SQL source).
    pub probes: u64,
}

impl MemTable {
    pub fn new(specs: Vec<ColumnSpec>, mut rows: Vec<Row>) -> Self {
        rows.sort_by_key(|r| r.axis);
        Self {
            specs,
            rows,
            probes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl TableSource for MemTable {
    fn specs(&self) -> &[ColumnSpec] {
        &self.specs
    }

    fn row_estimate(&self) -> Option<f64> {
        Some(self.rows.len() as f64)
    }

    fn plan(&mut self, target: usize) -> BoxFut<'_, Result<Plan, ErasError>> {
        let n = self.rows.len();
        let target = target.min(n).max(1);
        let mut bounds: Vec<i64> = Vec::with_capacity(target + 1);
        if n > 0 {
            for i in 0..target {
                let v = self.rows[i * n / target].axis;
                if bounds.last() != Some(&v) {
                    bounds.push(v);
                }
            }
            bounds.push(self.rows[n - 1].axis.saturating_add(1));
        }
        Box::pin(async move {
            Ok(Plan {
                bounds,
                from_stats: false,
                notes: vec!["equal-depth windows computed from all rows (in-memory source)".into()],
            })
        })
    }

    fn sample(&mut self, lo: i64, hi: i64, n: usize) -> BoxFut<'_, Result<Vec<Row>, ErasError>> {
        self.probes += 1;
        let start = self.rows.partition_point(|r| r.axis < lo);
        let out: Vec<Row> = self.rows[start..]
            .iter()
            .take_while(|r| r.axis < hi)
            .take(n)
            .cloned()
            .collect();
        Box::pin(async move { Ok(out) })
    }
}
