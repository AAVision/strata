//! `strata-fixtures`: load the synthetic messy database into a LOCAL fixture
//! database and write `ground_truth.json`.
//!
//! This is the only program in the repository that writes to a database. It
//! refuses any host other than localhost and any database whose name does not
//! start with `strata_fixture`.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use clap::Parser;
use sqlx::Connection;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use strata_fixtures::generate::{Counts, GenStats, Size, TABLES, TableStream};
use strata_fixtures::{safety, truth};

#[derive(Debug, Parser)]
#[command(
    name = "strata-fixtures",
    about = "Generate the synthetic fixture database (local only)"
)]
struct Args {
    /// Fixture database URL, e.g. postgres://strata_gen:strata_gen@localhost:54329/strata_fixture
    #[arg(long, env = "STRATA_FIXTURE_URL")]
    url: Option<String>,
    #[arg(long, value_enum, default_value = "xs")]
    size: Size,
    #[arg(long, default_value_t = 42)]
    seed: u64,
    /// Where to write the ground-truth JSON.
    #[arg(long, default_value = "fixtures/out/ground_truth.json")]
    ground_truth: PathBuf,
    /// Generate in memory and write only the ground truth; no database is touched.
    #[arg(long)]
    dry_run: bool,
    /// Also write synthetic application logs referencing fixture rows (app.log) and
    /// their per-line truth (logs_truth.json) into this directory. No database needed.
    #[arg(long)]
    logs: Option<PathBuf>,
    /// Lines in app.log.
    #[arg(long, default_value_t = 20_000)]
    log_lines: u64,
}

const DDL: &str = r#"
DROP SCHEMA IF EXISTS shop CASCADE;
CREATE SCHEMA shop;
CREATE TABLE shop.customers (
  id bigint PRIMARY KEY, created_at timestamptz NOT NULL, email text NOT NULL,
  phone text, country text NOT NULL, marketing_opt_in boolean NOT NULL);
CREATE TABLE shop.orders (
  id bigint PRIMARY KEY, customer_id bigint NOT NULL, created_at timestamptz NOT NULL,
  status text NOT NULL, total numeric(12,2) NOT NULL, currency text NOT NULL, metadata jsonb NOT NULL);
CREATE TABLE shop.order_items (
  id bigint PRIMARY KEY, order_id bigint NOT NULL, sku text NOT NULL,
  quantity integer NOT NULL, unit_price numeric(12,2) NOT NULL);
CREATE TABLE shop.payments (
  id bigint PRIMARY KEY, order_id bigint NOT NULL, created_at timestamptz NOT NULL,
  amount numeric(14,2) NOT NULL, method text NOT NULL, provider_ref text NOT NULL);
CREATE TABLE shop.events (
  id bigint PRIMARY KEY, created_at timestamptz NOT NULL, kind text NOT NULL, payload jsonb NOT NULL);
CREATE TABLE shop.audit_log (
  id bigint PRIMARY KEY, created_at timestamptz NOT NULL, actor text NOT NULL,
  action text NOT NULL, details jsonb NOT NULL);
CREATE TABLE shop.sessions (
  id uuid PRIMARY KEY, user_agent text NOT NULL, device text NOT NULL);
"#;

const POST_LOAD: &str = r#"
ALTER TABLE shop.orders ADD CONSTRAINT orders_customer_id_fkey
  FOREIGN KEY (customer_id) REFERENCES shop.customers(id);
ALTER TABLE shop.payments ADD CONSTRAINT payments_order_id_fkey
  FOREIGN KEY (order_id) REFERENCES shop.orders(id);
-- Orphans exist, so this FK is added NOT VALID (realistic for legacy schemas).
ALTER TABLE shop.order_items ADD CONSTRAINT order_items_order_id_fkey
  FOREIGN KEY (order_id) REFERENCES shop.orders(id) NOT VALID;
CREATE INDEX customers_created_at_idx ON shop.customers (created_at);
CREATE INDEX orders_created_at_idx ON shop.orders (created_at);
CREATE INDEX orders_customer_id_idx ON shop.orders (customer_id);
CREATE INDEX payments_order_id_idx ON shop.payments (order_id);
CREATE INDEX payments_created_at_idx ON shop.payments (created_at);
CREATE INDEX events_created_at_idx ON shop.events (created_at);
CREATE INDEX audit_log_created_at_idx ON shop.audit_log (created_at);
-- Deliberately NO index on shop.order_items(order_id): exercises FK-unindexed detection.
GRANT USAGE ON SCHEMA shop TO strata_ro;
GRANT SELECT ON ALL TABLES IN SCHEMA shop TO strata_ro;
ANALYZE;
"#;

const BATCH_ROWS: usize = 10_000;

fn generate_all(seed: u64, size: Size) -> GenStats {
    let counts = Counts::for_size(size);
    let mut stats = GenStats::default();
    let mut buf = String::with_capacity(BATCH_ROWS * 128);
    for (table, _) in TABLES {
        let mut s = TableStream::new(table, seed, counts);
        loop {
            buf.clear();
            if s.next_batch(&mut buf, BATCH_ROWS, &mut stats) == 0 {
                break;
            }
        }
    }
    stats
}

async fn load(url: &str, seed: u64, size: Size) -> Result<GenStats, Box<dyn std::error::Error>> {
    let opts = PgConnectOptions::from_str(url)?;
    let db = opts.get_database().unwrap_or_default().to_owned();
    safety::check_target(opts.get_host(), &db)?;
    let mut conn = PgConnection::connect_with(&opts).await?;
    println!(
        "connected to {}:{}/{db}; creating schema shop",
        opts.get_host(),
        opts.get_port()
    );
    sqlx::raw_sql(DDL).execute(&mut conn).await?;

    let counts = Counts::for_size(size);
    let mut stats = GenStats::default();
    let mut buf = String::with_capacity(BATCH_ROWS * 128);
    for (table, cols) in TABLES {
        let copy_sql = format!("COPY shop.{table} ({}) FROM STDIN", cols.join(", "));
        let mut copy = conn.copy_in_raw(&copy_sql).await?;
        let mut s = TableStream::new(table, seed, counts);
        loop {
            buf.clear();
            if s.next_batch(&mut buf, BATCH_ROWS, &mut stats) == 0 {
                break;
            }
            copy.send(buf.as_bytes()).await?;
        }
        let n = copy.finish().await?;
        println!("  {table:<12} {n:>12} rows");
    }
    println!("adding constraints and indexes, granting SELECT to strata_ro, running ANALYZE");
    sqlx::raw_sql(POST_LOAD).execute(&mut conn).await?;
    conn.close().await?;
    Ok(stats)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args = Args::parse();
    if args.url.is_none() {
        // Name used before the rename from StrataDB.
        args.url = std::env::var("STRATADB_FIXTURE_URL").ok();
    }
    if let Some(dir) = &args.logs {
        let (text, truth) = strata_fixtures::logs::generate(args.seed, args.size, args.log_lines);
        let res = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(dir.join("app.log"), text))
            .and_then(|()| {
                std::fs::write(
                    dir.join("logs_truth.json"),
                    serde_json::to_string(&truth).unwrap_or_default(),
                )
            });
        if let Err(e) = res {
            eprintln!("error writing logs: {e}");
            return ExitCode::FAILURE;
        }
        println!(
            "wrote {} ({} lines) and logs_truth.json",
            dir.join("app.log").display(),
            truth.lines
        );
        if args.url.is_none() && !args.dry_run {
            return ExitCode::SUCCESS;
        }
    }
    let stats = if args.dry_run {
        println!("dry run: generating in memory only (no database is touched)");
        generate_all(args.seed, args.size)
    } else {
        let Some(url) = args.url.as_deref() else {
            eprintln!("error: --url (or STRATA_FIXTURE_URL) is required unless --dry-run");
            return ExitCode::from(2);
        };
        match load(url, args.seed, args.size).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
        }
    };
    let gt = truth::build(args.seed, args.size, &stats);
    if let Some(parent) = args.ground_truth.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        eprintln!("error: create {}: {e}", parent.display());
        return ExitCode::from(1);
    }
    match serde_json::to_string_pretty(&gt).map(|s| std::fs::write(&args.ground_truth, s)) {
        Ok(Ok(())) => {
            println!(
                "ground truth: {} ({} defects, {} rows total)",
                args.ground_truth.display(),
                gt.defects.len(),
                gt.rows.values().sum::<u64>()
            );
            ExitCode::SUCCESS
        }
        Ok(Err(e)) => {
            eprintln!("error: write ground truth: {e}");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("error: serialize ground truth: {e}");
            ExitCode::from(1)
        }
    }
}
