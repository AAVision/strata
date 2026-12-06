//! `stratadb-bench`: macro benchmarks and regression checks.
//!
//! * `store-insert`: local SQLite write throughput (no target database needed).
//! * `compare`: compare criterion results against a saved baseline and fail on
//!   regressions beyond a threshold (used by the CI definition).
//!
//! Database-backed benchmarks (scan throughput, peak RSS during scans) arrive in
//! Phase 2 and are run by the maintainer against the local fixture database.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use serde::Serialize;
use stratadb_core::{ClaimBuilder, ClaimKind, Evidence, Subject};
use stratadb_store::{Store, repo};

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

#[derive(Debug, Parser)]
#[command(name = "stratadb-bench")]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Insert N claims into a temporary store in batches; report throughput and memory.
    StoreInsert {
        #[arg(long, default_value_t = 200_000)]
        rows: usize,
        #[arg(long, default_value_t = 1_000)]
        batch: usize,
        /// Write a JSON result here.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Compare criterion estimates (`new` vs a saved baseline) and fail on regressions.
    Compare {
        #[arg(long, default_value = "target/criterion")]
        criterion_dir: PathBuf,
        #[arg(long)]
        baseline: String,
        /// Allowed slowdown in percent before failing.
        #[arg(long, default_value_t = 10.0)]
        threshold_pct: f64,
    },
}

#[derive(Debug, Serialize)]
struct StoreInsertResult {
    benchmark: &'static str,
    rows: usize,
    batch: usize,
    seconds: f64,
    rows_per_second: f64,
    peak_rss_kib: Option<u64>,
    peak_heap_bytes: Option<u64>,
    os: &'static str,
    arch: &'static str,
    note: &'static str,
}

/// Peak resident set size. Linux: VmHWM from /proc. Elsewhere: not available
/// without unsafe FFI; measure externally with `/usr/bin/time -l` (macOS).
fn peak_rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines()
        .find(|l| l.starts_with("VmHWM:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
}

fn store_insert(rows: usize, batch: usize, out: Option<PathBuf>) -> Result<(), String> {
    #[cfg(feature = "dhat-heap")]
    let _profiler = dhat::Profiler::builder().testing().build();

    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let store = Store::open(dir.path().join("bench.db")).map_err(|e| e.to_string())?;
    let batch = batch.max(1);
    let start = Instant::now();
    let mut written = 0usize;
    while written < rows {
        let n = batch.min(rows - written);
        let claims: Vec<_> = (written..written + n)
            .map(|i| {
                ClaimBuilder::observed(
                    ClaimKind::TableExists,
                    Subject::Table {
                        schema: "bench".into(),
                        table: format!("t{i}"),
                    },
                    "bench",
                )
                .param("table", format!("bench.t{i}"))
                .param("rows", i)
                .evidence(Evidence::CatalogFact {
                    query_id: "q".into(),
                    description: "x".into(),
                })
                .build()
                .map_err(|e| e.to_string())
            })
            .collect::<Result<_, _>>()?;
        store
            .write(move |c| repo::insert_claims(c, &claims))
            .map_err(|e| e.to_string())?;
        written += n;
    }
    let secs = start.elapsed().as_secs_f64();

    #[cfg(feature = "dhat-heap")]
    let peak_heap = Some(dhat::HeapStats::get().max_bytes as u64);
    #[cfg(not(feature = "dhat-heap"))]
    let peak_heap = None;

    let r = StoreInsertResult {
        benchmark: "store-insert",
        rows,
        batch,
        seconds: secs,
        rows_per_second: rows as f64 / secs,
        peak_rss_kib: peak_rss_kib(),
        peak_heap_bytes: peak_heap,
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        note: "local SQLite only; no target database involved",
    };
    let json = serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?;
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(&p, json).map_err(|e| format!("write {}: {e}", p.display()))?;
    }
    Ok(())
}

fn mean_ns(path: &Path) -> Option<f64> {
    let s = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.get("mean")?.get("point_estimate")?.as_f64()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect(&p, out);
            } else if p.file_name().is_some_and(|n| n == "estimates.json")
                && p.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n == "new")
            {
                out.push(p);
            }
        }
    }
}

fn compare(dir: &Path, baseline: &str, threshold_pct: f64) -> Result<bool, String> {
    let mut news = Vec::new();
    collect(dir, &mut news);
    if news.is_empty() {
        return Err(format!("no criterion results under {}", dir.display()));
    }
    news.sort();
    let mut ok = true;
    let mut compared = 0;
    for new in news {
        let Some(bench_dir) = new.parent().and_then(Path::parent) else {
            continue;
        };
        let base = bench_dir.join(baseline).join("estimates.json");
        let (Some(n), Some(b)) = (mean_ns(&new), mean_ns(&base)) else {
            continue;
        };
        compared += 1;
        let change = (n - b) / b * 100.0;
        let verdict = if change > threshold_pct {
            ok = false;
            "REGRESSION"
        } else {
            "ok"
        };
        let name = bench_dir.strip_prefix(dir).unwrap_or(bench_dir).display();
        println!("{verdict:<10} {name:<50} {b:>12.1} ns -> {n:>12.1} ns ({change:+.1}%)");
    }
    if compared == 0 {
        return Err(format!("no benchmarks have a '{baseline}' baseline"));
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let args = Args::parse();
    let r = match args.cmd {
        Cmd::StoreInsert { rows, batch, out } => store_insert(rows, batch, out).map(|()| true),
        Cmd::Compare {
            criterion_dir,
            baseline,
            threshold_pct,
        } => compare(&criterion_dir, &baseline, threshold_pct),
    };
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
