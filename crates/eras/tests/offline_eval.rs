//! End-to-end: generator XS fixture (in memory) → era engine → ground truth.
//! Thresholds here are regression floors, not the published numbers
//! (those come from `stratadb eval --offline` and live in docs/performance).

use stratadb_eras::eval::{Truth, evaluate};
use stratadb_eras::{DetectParams, ScanOptions, Sensitivity, ValueHasher, fixture, scan_fixture};
use stratadb_fixtures::generate::Size;

#[tokio::test]
async fn xs_fixture_against_ground_truth() {
    let seed = 42;
    let (mut tables, stats) = fixture::generate(seed, Size::Xs).expect("generate");
    let truth_full = stratadb_fixtures::truth::build(seed, Size::Xs, &stats);
    let truth: Truth =
        serde_json::from_value(serde_json::to_value(&truth_full).expect("json")).expect("truth");
    let opts = ScanOptions {
        params: DetectParams::for_sensitivity(Sensitivity::Conservative),
        ..ScanOptions::default()
    };
    let report = scan_fixture(&mut tables, &opts, &ValueHasher::new([3; 32]))
        .await
        .expect("scan");
    let r = evaluate(&truth, &report.tables, &report.faults, "conservative");
    for t in &report.tables {
        eprintln!(
            "{}: axis={:?} skipped={:?} windows={}",
            t.table,
            t.axis.as_ref().map(|a| (&a.column, a.kind)),
            t.skipped,
            t.windows.len()
        );
        for b in &t.boundaries {
            eprintln!(
                "  {} {} → {} gradual={} refined={}({}) conf={:.2} cols={:?}",
                b.id,
                b.lo_label,
                b.hi_label,
                b.gradual,
                b.refined,
                b.refine_queries,
                b.confidence,
                b.columns
            );
            for c in &b.changes {
                eprintln!(
                    "     {}.{:?} psi={:.2} q={:.1e} {}",
                    c.column, c.feature, c.effect, c.q_adj, c.note
                );
            }
        }
        for f in &t.fossils {
            eprintln!("  fossil {} {:?}", f.lo_label, f.columns);
        }
    }
    for f in &report.faults {
        eprintln!(
            "fault {} {} → {} tables={:?} chance={:.3} is_fault={}",
            f.id, f.lo_label, f.hi_label, f.tables, f.chance, f.is_fault
        );
    }
    eprintln!("{}", serde_json::to_string_pretty(&r).expect("json"));
    assert_eq!(
        r.control_table_boundaries, 0,
        "control table must stay clean"
    );
    assert!(r.recall >= 0.7, "recall {}", r.recall);
    assert!(r.precision >= 0.7, "precision {}", r.precision);
}
