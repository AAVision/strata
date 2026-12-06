use std::io::Write;

use strata_evidence_sources::contract::run_all;
use strata_evidence_sources::{CommonFilter, Level, QueryRequest, TimeRange};
use strata_source_files::{FileSource, MAX_LINE, fetch_raw};

fn write_fixture(dir: &std::path::Path) {
    let mut a = std::fs::File::create(dir.join("app.log")).expect("create");
    for i in 0..500 {
        writeln!(
            a,
            "2024-01-02T03:{:02}:{:02}Z INFO request done order_id={} took {}ms",
            i / 60 % 60,
            i % 60,
            1000 + i,
            i % 300
        )
        .expect("w");
        if i % 50 == 0 {
            writeln!(a, "2024-01-02T03:{:02}:{:02}Z ERROR failed\nTraceback (most recent call last):\n  File \"x.py\", line 1, in f\nKeyError: 'a'", i / 60 % 60, i % 60).expect("w");
        }
    }
    // Hostile lines: huge, invalid UTF-8, deep JSON.
    let huge = "x".repeat(MAX_LINE + 10_000);
    writeln!(a, "2024-01-02T04:00:00Z WARN {huge}").expect("w");
    a.write_all(b"2024-01-02T04:00:01Z INFO bad \xff\xfe bytes\n")
        .expect("w");
    writeln!(a, "{}{}", "{\"a\":".repeat(5000), "}".repeat(5000)).expect("w");
    // A gzip file with JSON lines.
    let gz = std::fs::File::create(dir.join("old.log.gz")).expect("gz");
    let mut enc = flate2::write::GzEncoder::new(gz, flate2::Compression::fast());
    for i in 0..200 {
        writeln!(enc, r#"{{"timestamp":"2024-01-01T10:00:{:02}Z","level":"info","message":"m{i}","customer_id":{i}}}"#, i % 60).expect("w");
    }
    enc.finish().expect("finish");
}

fn req() -> QueryRequest {
    QueryRequest {
        streams: vec![],
        range: TimeRange {
            start_ms: 0,
            end_ms: i64::MAX,
        },
        filter: CommonFilter::default(),
        max_events: 100_000,
        max_api_calls: 0,
        max_duration_ms: 0,
    }
}

#[tokio::test]
async fn file_source_passes_the_contract_suite() {
    let dir = std::env::temp_dir().join(format!("strata-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    write_fixture(&dir);
    let src = FileSource::new("files-test", vec![dir.clone()]).expect("source");
    // Files are read in name order; app.log is time-ordered, old.log.gz too.
    let report = run_all(&src, req(), &src.reads, false)
        .await
        .expect("contract");
    assert_eq!(report.events, 500 + 10 * 4 + 3 + 200, "{:?}", report.checks);

    // Level filter keeps continuation lines (no level) for downstream joining, drops INFO.
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let mut r = req();
    r.filter = CommonFilter {
        min_level: Some(Level::Error),
        ..CommonFilter::default()
    };
    let h = tokio::spawn(async move {
        let mut v = Vec::new();
        while let Some(b) = rx.recv().await {
            v.extend(b);
        }
        v
    });
    let out = strata_evidence_sources::EvidenceSource::query(&src, r, tx, Default::default())
        .await
        .expect("q");
    let evs = h.await.expect("join");
    assert!(
        evs.iter()
            .all(|e| e.level.is_none_or(|l| l >= Level::Error))
    );
    assert!(evs.iter().any(|e| e.message.starts_with("Traceback")));
    assert_eq!(out.stats.events_received, 500 + 40 + 3 + 200);

    // Hostile lines are bounded and flagged; ids extracted from text and JSON.
    let all = {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let h = tokio::spawn(async move {
            let mut v = Vec::new();
            while let Some(b) = rx.recv().await {
                v.extend(b);
            }
            v
        });
        strata_evidence_sources::EvidenceSource::query(&src, req(), tx, Default::default())
            .await
            .expect("q");
        h.await.expect("join")
    };
    assert!(
        all.iter().filter(|e| e.truncated).count() >= 2,
        "huge and invalid-UTF-8 lines flagged"
    );
    assert!(all.iter().any(|e| e.ids.iter().any(|i| i.value == "1007")));
    assert!(all.iter().any(|e| e.ids.iter().any(|i| i.value == "199")));
    // Raw re-fetch by reference returns the original line.
    let e = all
        .iter()
        .find(|e| e.message.contains("order_id=1003"))
        .expect("line");
    assert!(
        fetch_raw(&e.raw_ref)
            .expect("raw")
            .expect("some")
            .contains("order_id=1003")
    );
    std::fs::remove_dir_all(&dir).ok();
}
