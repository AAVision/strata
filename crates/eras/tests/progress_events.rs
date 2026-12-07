//! The Dig Site loader draws its steps from these events: phases in order,
//! every started table finished, and the JSON shape the UI expects.

use std::sync::Mutex;

use strata_eras::{ScanEvent, ScanOptions, ValueHasher, fixture, scan_fixture_with_events};
use strata_fixtures::generate::Size;

#[tokio::test]
async fn fixture_scan_reports_phases_and_tables() {
    let (mut tables, _) = fixture::generate(42, Size::Xs).expect("generate");
    let n = tables.len();
    let seen: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());
    let on_event = |e: ScanEvent| {
        if let Ok(mut v) = seen.lock() {
            v.push(serde_json::to_value(&e).expect("json"));
        }
    };
    let report = scan_fixture_with_events(
        &mut tables,
        &ScanOptions::default(),
        &ValueHasher::new([1; 32]),
        &on_event,
    )
    .await
    .expect("scan");
    let events = seen.into_inner().expect("lock");
    let kind = |t: &str| events.iter().filter(|e| e["type"] == t).count();
    let phases: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "phase")
        .filter_map(|e| e["phase"].as_str())
        .collect();
    assert_eq!(phases, ["sample", "compare"]);
    assert_eq!(kind("table_started"), n);
    assert_eq!(kind("table_done"), n);
    assert_eq!(
        events.first().map(|e| e["type"].clone()),
        Some("phase".into())
    );
    assert_eq!(
        events.last().map(|e| e["phase"].clone()),
        Some("compare".into())
    );
    let changes: u64 = events
        .iter()
        .filter(|e| e["type"] == "table_done")
        .filter_map(|e| e["boundaries"].as_u64())
        .sum();
    let in_report: usize = report.tables.iter().map(|t| t.boundaries.len()).sum();
    assert_eq!(changes as usize, in_report);
}
