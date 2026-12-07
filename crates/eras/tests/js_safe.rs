//! Reports travel to the desktop UI and back (export). JavaScript numbers are
//! exact only up to 2^53, so no integer in a report may exceed that.

use strata_eras::{ScanOptions, ValueHasher, fixture, scan_fixture};
use strata_fixtures::generate::Size;

fn check(v: &serde_json::Value, path: &str, bad: &mut Vec<String>) {
    const MAX_SAFE: u64 = (1 << 53) - 1;
    match v {
        serde_json::Value::Number(n) => {
            if n.as_u64().is_some_and(|x| x > MAX_SAFE)
                || n.as_i64().is_some_and(|x| x.unsigned_abs() > MAX_SAFE)
            {
                bad.push(format!("{path} = {n}"));
            }
        }
        serde_json::Value::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, x)| check(x, &format!("{path}[{i}]"), bad)),
        serde_json::Value::Object(o) => o
            .iter()
            .for_each(|(k, x)| check(x, &format!("{path}.{k}"), bad)),
        _ => {}
    }
}

#[tokio::test]
async fn report_json_survives_javascript() {
    let (mut tables, _) = fixture::generate(42, Size::Xs).expect("generate");
    let report = scan_fixture(
        &mut tables,
        &ScanOptions::default(),
        &ValueHasher::new([3; 32]),
    )
    .await
    .expect("scan");
    let json = serde_json::to_value(&report).expect("json");
    let text = json.to_string();
    assert!(
        text.contains("\"category\":\""),
        "fixture report should contain hashed categories"
    );
    let mut bad = Vec::new();
    check(&json, "report", &mut bad);
    assert!(
        bad.is_empty(),
        "integers beyond 2^53: {:?}",
        &bad[..bad.len().min(10)]
    );
    // And it round-trips (what era_report_html receives).
    let back: strata_eras::EraReport = serde_json::from_value(json).expect("round trip");
    assert_eq!(back.tables.len(), report.tables.len());
}
