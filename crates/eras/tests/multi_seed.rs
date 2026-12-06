//! Same pipeline over several seeds and every sensitivity. Prints the table;
//! asserts regression floors. Run with --release (about a minute).

use stratadb_eras::eval::{Truth, evaluate, markdown};
use stratadb_eras::{DetectParams, ScanOptions, Sensitivity, ValueHasher, fixture, scan_fixture};
use stratadb_fixtures::generate::Size;

#[tokio::test]
#[ignore = "slow in debug builds; run with --release -- --ignored"]
async fn several_seeds_all_sensitivities() {
    let mut results = Vec::new();
    for seed in [1u64, 7, 42, 1234, 99_999] {
        for sens in Sensitivity::ALL {
            let (mut tables, stats) = fixture::generate(seed, Size::Xs).expect("generate");
            let tf = stratadb_fixtures::truth::build(seed, Size::Xs, &stats);
            let truth: Truth =
                serde_json::from_value(serde_json::to_value(&tf).expect("j")).expect("t");
            let opts = ScanOptions {
                params: DetectParams::for_sensitivity(sens),
                ..ScanOptions::default()
            };
            let rep = scan_fixture(&mut tables, &opts, &ValueHasher::new([5; 32]))
                .await
                .expect("scan");
            let r = evaluate(
                &truth,
                &rep.tables,
                &rep.faults,
                &format!("{sens:?}").to_lowercase(),
            );
            for fp in &r.false_positives {
                eprintln!(
                    "seed {seed} {sens:?} FP {} {} {} {:?} {}",
                    fp.table, fp.lo, fp.hi, fp.columns, fp.top_feature
                );
            }
            for d in r
                .defects
                .iter()
                .filter(|d| !d.found || d.contains_truth == Some(false))
            {
                eprintln!(
                    "seed {seed} {sens:?} {} found={} contains={:?} err_h={:?}",
                    d.id, d.found, d.contains_truth, d.error_hours
                );
            }
            results.push(r);
        }
    }
    eprintln!("{}", markdown(&results));
    for r in &results {
        if r.sensitivity == "conservative" {
            assert!(
                r.precision >= 0.8 && r.recall >= 0.8,
                "seed {} {:?}",
                r.seed,
                (r.precision, r.recall)
            );
        }
    }
}
