//! `stratadb eras` (scan a database) and `stratadb eval` (score against ground truth).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use stratadb_eras::eval::{Truth, evaluate, markdown};
use stratadb_eras::report::html;
use stratadb_eras::{DbScan, DetectParams, EraReport, ScanOptions, Sensitivity, ValueHasher};
use stratadb_fixtures::generate::Size;
use stratadb_pg_connector::SessionLimits;
use stratadb_pg_connector::explain::CostPolicy;
use stratadb_profiler::schema::DiscoverOptions;
use stratadb_store::{Store, repo};

use crate::commands::{CliError, open_pool};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Sens {
    Conservative,
    Balanced,
    Sensitive,
}

impl From<Sens> for Sensitivity {
    fn from(s: Sens) -> Self {
        match s {
            Sens::Conservative => Sensitivity::Conservative,
            Sens::Balanced => Sensitivity::Balanced,
            Sens::Sensitive => Sensitivity::Sensitive,
        }
    }
}

#[derive(Debug, Args)]
pub struct ErasArgs {
    /// Saved connection name.
    pub name: String,
    /// Only these tables (schema.table); repeatable. Default: all ordinary tables.
    #[arg(long = "table")]
    pub tables: Vec<String>,
    /// Axis override: schema.table=column; repeatable.
    #[arg(long = "axis")]
    pub axis: Vec<String>,
    #[arg(long, value_enum, default_value = "conservative")]
    pub sensitivity: Sens,
    /// Target windows per table (capped at 2000; small tables get fewer).
    #[arg(long, default_value_t = 256)]
    pub windows: usize,
    /// Sampled rows per window.
    #[arg(long, default_value_t = 256)]
    pub rows_per_window: usize,
    /// Refuse sample queries whose planner cost exceeds this.
    #[arg(long, default_value_t = 1_000_000.0)]
    pub max_cost: f64,
    /// Write the JSON report here (default: print a summary).
    #[arg(long)]
    pub json: Option<PathBuf>,
    /// Write a self-contained HTML report here.
    #[arg(long)]
    pub html: Option<PathBuf>,
    /// Do not save the report and claims to the local store.
    #[arg(long)]
    pub no_save: bool,
}

fn value_hasher() -> (ValueHasher, Option<String>) {
    match stratadb_store::secrets::value_hash_key().and_then(|k| ValueHasher::from_hex(&k)) {
        Some(h) => (h, None),
        None => (
            ValueHasher::ephemeral(),
            Some("no OS keychain: value hashes use a per-run key and cannot be compared with other runs".into()),
        ),
    }
}

fn print_summary(r: &EraReport) {
    println!(
        "Era report ({}), sensitivity {:?}",
        r.source, r.options.params.sensitivity
    );
    for t in &r.tables {
        match &t.skipped {
            Some(why) => println!("\n{}  SKIPPED: {why}", t.table),
            None => {
                let axis = t
                    .axis
                    .as_ref()
                    .map_or("-".into(), |a| format!("{} ({:?})", a.column, a.kind));
                println!(
                    "\n{}  axis {axis}, {} windows, {} sampled rows, {} boundaries, {} fossils",
                    t.table,
                    t.windows.len(),
                    t.sampled_rows,
                    t.boundaries.len(),
                    t.fossils.len()
                );
                for b in &t.boundaries {
                    println!(
                        "  [INFERRED {:?} {:.2}] {} {} → {}{}  {}",
                        b.band,
                        b.confidence,
                        b.id,
                        b.lo_label,
                        b.hi_label,
                        if b.gradual { " (gradual)" } else { "" },
                        b.columns.join(", ")
                    );
                    for c in &b.changes {
                        println!("      {}: {}", c.column, c.note);
                    }
                }
            }
        }
    }
    for f in &r.faults {
        println!(
            "\n[INFERRED] {}: boundaries in {} tables within [{}, {}]; chance {:.3}{}",
            f.id,
            f.tables.len(),
            f.lo_label,
            f.hi_label,
            f.chance,
            if f.is_fault {
                ""
            } else {
                " (weak co-occurrence, not a fault)"
            }
        );
    }
}

fn write_outputs(
    r: &EraReport,
    json: Option<&PathBuf>,
    html_path: Option<&PathBuf>,
) -> Result<(), CliError> {
    if let Some(p) = json {
        std::fs::write(p, serde_json::to_vec_pretty(r)?)
            .map_err(|e| CliError::Usage(format!("write {}: {e}", p.display())))?;
        println!("wrote {}", p.display());
    }
    if let Some(p) = html_path {
        std::fs::write(p, html(r))
            .map_err(|e| CliError::Usage(format!("write {}: {e}", p.display())))?;
        println!("wrote {}", p.display());
    }
    Ok(())
}

pub async fn eras(store: &Store, a: ErasArgs, limits: SessionLimits) -> Result<ExitCode, CliError> {
    let (rec, pool) = open_pool(store, &a.name, limits).await?;
    let snap = stratadb_profiler::discover(&pool, DiscoverOptions::default()).await?;
    let axis_overrides = a
        .axis
        .iter()
        .map(|s| {
            s.split_once('=')
                .map(|(t, c)| (t.to_owned(), c.to_owned()))
                .ok_or_else(|| {
                    CliError::Usage(format!("--axis expects schema.table=column, got {s}"))
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let opts = DbScan {
        scan: ScanOptions {
            target_windows: a.windows,
            rows_per_window: a.rows_per_window,
            params: DetectParams::for_sensitivity(a.sensitivity.into()),
            ..ScanOptions::default()
        },
        tables: a.tables.clone(),
        axis_overrides,
        cost: CostPolicy {
            max_total_cost: a.max_cost,
            ..CostPolicy::default()
        },
        source_label: format!(
            "connection '{}' ({}@{}/{})",
            rec.name, rec.username, rec.host, rec.dbname
        ),
        fault_tolerance_us: None,
    };
    let (hasher, hasher_note) = value_hasher();
    let on_event = |e: stratadb_eras::ScanEvent| {
        if let stratadb_eras::ScanEvent::TableStarted {
            table,
            index,
            total,
        } = e
        {
            eprintln!("[{}/{}] {table}", index + 1, total);
        }
    };
    let mut report = stratadb_eras::scan_database(&pool, &snap, &opts, &hasher, None, &on_event)
        .await
        .map_err(|e| CliError::Usage(e.to_string()))?;
    pool.close().await;
    if let Some(n) = hasher_note {
        report.caveats.push(n);
    }
    if !a.no_save {
        let meta = repo::EraReportMeta {
            id: blake3::hash(format!("{}{}", rec.name, report.generated_at).as_bytes()).to_hex()
                [..16]
                .to_owned(),
            connection: rec.id.clone(),
            created_at: repo::now_unix(),
            sensitivity: format!("{:?}", report.options.params.sensitivity).to_lowercase(),
            tables: report.tables.len() as i64,
            boundaries: report
                .tables
                .iter()
                .map(|t| t.boundaries.len() as i64)
                .sum(),
            faults: report.faults.iter().filter(|f| f.is_fault).count() as i64,
        };
        let json = serde_json::to_string(&report)?;
        let claims = report.claims.clone();
        store.write(move |c| repo::insert_era_report(c, &meta, &json))?;
        store.write(move |c| repo::insert_claims(c, &claims))?;
    }
    write_outputs(&report, a.json.as_ref(), a.html.as_ref())?;
    if a.json.is_none() {
        print_summary(&report);
    }
    Ok(ExitCode::SUCCESS)
}

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// Evaluate in memory against the generator (XS only; no database).
    #[arg(long, conflicts_with_all = ["conn", "truth"])]
    pub offline: bool,
    /// Saved connection pointing at a fixture database loaded by stratadb-fixtures.
    #[arg(long)]
    pub conn: Option<String>,
    /// ground_truth.json written by stratadb-fixtures (required with --conn).
    #[arg(long, requires = "conn")]
    pub truth: Option<PathBuf>,
    /// Generator seeds for --offline (repeatable).
    #[arg(long = "seed", default_values_t = [42u64])]
    pub seeds: Vec<u64>,
    /// Sensitivities to evaluate (repeatable). Default: all three.
    #[arg(long = "sensitivity", value_enum)]
    pub sensitivities: Vec<Sens>,
    /// Write per-run results as JSON.
    #[arg(long)]
    pub json: Option<PathBuf>,
    /// Write a markdown summary (for docs/performance).
    #[arg(long)]
    pub markdown: Option<PathBuf>,
    /// Also write the HTML era report of the first run.
    #[arg(long)]
    pub html: Option<PathBuf>,
}

pub async fn eval(store: &Store, a: EvalArgs, limits: SessionLimits) -> Result<ExitCode, CliError> {
    let sens: Vec<Sensitivity> = if a.sensitivities.is_empty() {
        Sensitivity::ALL.to_vec()
    } else {
        a.sensitivities.iter().map(|s| (*s).into()).collect()
    };
    let mut results = Vec::new();
    let mut first_report: Option<EraReport> = None;
    let started = std::time::Instant::now();
    if a.offline {
        for &seed in &a.seeds {
            for &s in &sens {
                let (mut tables, stats) =
                    stratadb_eras::fixture::generate(seed, Size::Xs).map_err(CliError::Usage)?;
                let tf = stratadb_fixtures::truth::build(seed, Size::Xs, &stats);
                let truth: Truth = serde_json::from_value(serde_json::to_value(&tf)?)?;
                let opts = ScanOptions {
                    params: DetectParams::for_sensitivity(s),
                    ..ScanOptions::default()
                };
                let report =
                    stratadb_eras::scan_fixture(&mut tables, &opts, &ValueHasher::ephemeral())
                        .await
                        .map_err(|e| CliError::Usage(e.to_string()))?;
                results.push(evaluate(
                    &truth,
                    &report.tables,
                    &report.faults,
                    &format!("{s:?}").to_lowercase(),
                ));
                first_report.get_or_insert(report);
                eprintln!(
                    "seed {seed} {s:?} done ({:.1}s elapsed)",
                    started.elapsed().as_secs_f64()
                );
            }
        }
    } else {
        let (Some(conn), Some(truth_path)) = (a.conn.as_ref(), a.truth.as_ref()) else {
            return Err(CliError::Usage(
                "use --offline, or --conn NAME --truth ground_truth.json".into(),
            ));
        };
        let truth: Truth = serde_json::from_slice(
            &std::fs::read(truth_path)
                .map_err(|e| CliError::Usage(format!("read {}: {e}", truth_path.display())))?,
        )?;
        let (rec, pool) = open_pool(store, conn, limits).await?;
        let snap = stratadb_profiler::discover(&pool, DiscoverOptions::default()).await?;
        let (hasher, _) = value_hasher();
        for &s in &sens {
            let opts = DbScan {
                scan: ScanOptions {
                    params: DetectParams::for_sensitivity(s),
                    ..ScanOptions::default()
                },
                tables: snap
                    .tables
                    .iter()
                    .filter(|t| t.schema == "shop")
                    .map(|t| t.qualified_name())
                    .collect(),
                axis_overrides: Vec::new(),
                cost: CostPolicy::default(),
                source_label: format!("fixture connection '{}'", rec.name),
                fault_tolerance_us: None,
            };
            let report = stratadb_eras::scan_database(&pool, &snap, &opts, &hasher, None, &|_| {})
                .await
                .map_err(|e| CliError::Usage(e.to_string()))?;
            results.push(evaluate(
                &truth,
                &report.tables,
                &report.faults,
                &format!("{s:?}").to_lowercase(),
            ));
            first_report.get_or_insert(report);
            eprintln!(
                "{s:?} done ({:.1}s elapsed)",
                started.elapsed().as_secs_f64()
            );
        }
        pool.close().await;
    }
    let md = markdown(&results);
    println!("{md}");
    for r in &results {
        for d in r.defects.iter().filter(|d| !d.found) {
            println!(
                "seed {} {}: missed {} ({}, {})",
                r.seed, r.sensitivity, d.id, d.kind, d.table
            );
        }
        for fp in &r.false_positives {
            println!(
                "seed {} {}: false positive {} {} {} → {} ({})",
                r.seed,
                r.sensitivity,
                fp.table,
                fp.boundary,
                fp.lo,
                fp.hi,
                fp.columns.join(", ")
            );
        }
    }
    if let Some(p) = &a.json {
        std::fs::write(p, serde_json::to_vec_pretty(&results)?)
            .map_err(|e| CliError::Usage(e.to_string()))?;
    }
    if let Some(p) = &a.markdown {
        std::fs::write(p, &md).map_err(|e| CliError::Usage(e.to_string()))?;
    }
    if let (Some(p), Some(r)) = (&a.html, &first_report) {
        std::fs::write(p, html(r)).map_err(|e| CliError::Usage(e.to_string()))?;
    }
    Ok(ExitCode::SUCCESS)
}
