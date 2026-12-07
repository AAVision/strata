//! Batched sampling (one `sample_many` call per batch, i.e. one database
//! round trip) must give exactly the same eras as one call per sub-range,
//! with far fewer calls.

use strata_eras::scan::{BoxFut, Plan, TableSource, scan_table};
use strata_eras::summary::{ColumnSpec, Row};
use strata_eras::{ErasError, ScanOptions, ValueHasher, fixture};
use strata_fixtures::generate::Size;

/// Wraps the in-memory table and counts calls, like round trips to PostgreSQL.
struct Counting<'a> {
    inner: &'a mut strata_eras::mem::MemTable,
    batched: bool,
    calls: u64,
}

impl TableSource for Counting<'_> {
    fn specs(&self) -> &[ColumnSpec] {
        self.inner.specs()
    }
    fn row_estimate(&self) -> Option<f64> {
        self.inner.row_estimate()
    }
    fn plan(&mut self, target: usize) -> BoxFut<'_, Result<Plan, ErasError>> {
        self.calls += 1;
        self.inner.plan(target)
    }
    fn sample(&mut self, lo: i64, hi: i64, n: usize) -> BoxFut<'_, Result<Vec<Row>, ErasError>> {
        self.calls += 1;
        self.inner.sample(lo, hi, n)
    }
    fn sample_many<'a>(
        &'a mut self,
        ranges: &'a [(i64, i64)],
        n: usize,
    ) -> BoxFut<'a, Result<Vec<Vec<Row>>, ErasError>> {
        Box::pin(async move {
            if !self.batched {
                let mut out = Vec::new();
                for &(lo, hi) in ranges {
                    out.push(self.sample(lo, hi, n).await?);
                }
                return Ok(out);
            }
            self.calls += 1; // one round trip for the whole batch
            let mut out = Vec::new();
            for &(lo, hi) in ranges {
                out.push(self.inner.sample(lo, hi, n).await?);
            }
            Ok(out)
        })
    }
}

#[tokio::test]
async fn batched_sampling_is_identical_with_far_fewer_round_trips() {
    let (mut tables, _) = fixture::generate(42, Size::Xs).expect("generate");
    let opts = ScanOptions::default();
    let hasher = ValueHasher::new([3; 32]);
    let (mut one_by_one, mut batched) = (0u64, 0u64);
    let mut compared = 0;
    for t in tables.iter_mut() {
        let Ok(ax) = t.axis.clone() else { continue };
        let mut a = Counting {
            inner: &mut t.source,
            batched: false,
            calls: 0,
        };
        let ra = scan_table(&t.name, &ax, &mut a, &opts, &hasher, None, None)
            .await
            .expect("scan");
        let ca = a.calls;
        let mut b = Counting {
            inner: &mut t.source,
            batched: true,
            calls: 0,
        };
        let rb = scan_table(&t.name, &ax, &mut b, &opts, &hasher, None, None)
            .await
            .expect("scan");
        assert_eq!(
            serde_json::to_value(&ra).expect("json"),
            serde_json::to_value(&rb).expect("json"),
            "{}: batched result differs",
            t.name
        );
        eprintln!("{}: {} calls one-by-one, {} batched", t.name, ca, b.calls);
        one_by_one += ca;
        batched += b.calls;
        compared += 1;
    }
    assert!(compared >= 3);
    eprintln!(
        "total: {one_by_one} → {batched} round trips ({:.0}× fewer)",
        one_by_one as f64 / batched as f64
    );
    assert!(
        one_by_one >= 50 * batched / 2,
        "expected a large reduction: {one_by_one} → {batched}"
    );
}
