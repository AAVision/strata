//! `strata` command-line interface.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // a CLI prints to stdout by design

mod commands;
mod credentials;
mod cw;
mod eras;
mod seance;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use strata_pg_connector::SessionLimits;

#[derive(Debug, Parser)]
#[command(
    name = "strata",
    version,
    about = "Read-only PostgreSQL archaeology and log investigation"
)]
struct Cli {
    /// Local metadata store (SQLite). Defaults to the OS app-data directory.
    #[arg(long, env = "STRATA_STORE", global = true)]
    store: Option<PathBuf>,

    /// statement_timeout for every query against the target, in seconds.
    #[arg(long, default_value_t = 30, global = true)]
    statement_timeout: u64,

    /// Maximum connections to the target database (1..=8).
    #[arg(long, default_value_t = 2, global = true)]
    max_connections: u32,

    /// Verbose logs on stderr (repeat for more).
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Manage saved connections (passwords go to the OS keychain, never to files).
    #[command(subcommand)]
    Conn(ConnCommand),
    /// Check which read-only safety layers are active for a connection.
    Doctor {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Discover tables, columns, keys and indexes (catalog metadata only).
    Schema {
        name: String,
        #[arg(long)]
        json: bool,
        /// Do not save the snapshot and claims to the local store.
        #[arg(long)]
        no_save: bool,
        #[arg(long, default_value_t = 10_000)]
        max_tables: i64,
    },
    /// Check a SQL statement against the read-only SQL guard (offline; nothing is executed).
    Guard { sql: String },
    /// Print where the local store lives.
    StorePath,
    /// CloudWatch Logs (read-only): profiles, validate, groups, query, insights.
    #[command(subcommand)]
    Cw(cw::CwCommand),
    /// Detect eras (column-signature boundaries) in a database, read-only and sampled.
    Eras(eras::ErasArgs),
    /// Score era detection against the fixture generator's ground truth.
    Eval(eras::EvalArgs),
    /// The biography of one row (read-only; values masked).
    Seance(seance::SeanceArgs),
}

#[derive(Debug, Subcommand)]
enum ConnCommand {
    /// Add or update a connection, from --url or from --host/--db/--user.
    /// A password inside the URL goes to the OS keychain; the URL itself is never stored.
    Add {
        name: String,
        /// postgres://user[:password]@host[:port]/db[?sslmode=...]. Prefer the STRATA_URL
        /// environment variable over the flag if the URL contains a password (shell history).
        #[arg(long, env = "STRATA_URL", conflicts_with_all = ["host", "db", "user"])]
        url: Option<String>,
        #[arg(long, required_unless_present = "url")]
        host: Option<String>,
        #[arg(long, default_value_t = 5432)]
        port: u16,
        #[arg(long, required_unless_present = "url")]
        db: Option<String>,
        #[arg(long, required_unless_present = "url")]
        user: Option<String>,
        #[arg(long, default_value = "prefer")]
        sslmode: String,
        #[arg(long)]
        ssl_root_cert: Option<String>,
        /// Do not store a password (use PGPASSWORD, ~/.pgpass, or a prompt each time).
        #[arg(long)]
        no_password: bool,
    },
    /// List saved connections.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove a saved connection and its keychain entry.
    Remove { name: String },
}

fn init_tracing(verbosity: u8) {
    let level = match verbosity {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

fn default_store_path() -> Result<PathBuf, commands::CliError> {
    strata_store::default_path().ok_or_else(|| {
        commands::CliError::Usage("cannot determine app-data dir; pass --store".into())
    })
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut cli = Cli::parse();
    if cli.store.is_none() {
        cli.store = strata_core::env::var("STORE").map(PathBuf::from);
    }
    init_tracing(cli.verbose);
    let limits = SessionLimits {
        statement_timeout: Duration::from_secs(cli.statement_timeout),
        max_connections: cli.max_connections,
        ..SessionLimits::default()
    };
    let result = async {
        let store_path = match &cli.store {
            Some(p) => p.clone(),
            None => default_store_path()?,
        };
        match cli.command {
            Command::Guard { sql } => commands::guard(&sql),
            Command::Cw(c) => cw::run(c).await,
            Command::StorePath => {
                println!("{}", store_path.display());
                Ok(ExitCode::SUCCESS)
            }
            Command::Conn(c) => {
                let store = strata_store::Store::open(&store_path)?;
                match c {
                    ConnCommand::Add {
                        name,
                        url,
                        host,
                        port,
                        db,
                        user,
                        sslmode,
                        ssl_root_cert,
                        no_password,
                    } => match url.or_else(|| strata_core::env::var("URL")) {
                        Some(u) => commands::conn_add_url(&store, &name, &u, !no_password),
                        None => commands::conn_add(
                            &store,
                            commands::NewConn {
                                name,
                                host: host.unwrap_or_default(),
                                port,
                                db: db.unwrap_or_default(),
                                user: user.unwrap_or_default(),
                                sslmode,
                                ssl_root_cert,
                            },
                            !no_password,
                        ),
                    },
                    ConnCommand::List { json } => commands::conn_list(&store, json),
                    ConnCommand::Remove { name } => commands::conn_remove(&store, &name),
                }
            }
            Command::Eras(a) => {
                let store = strata_store::Store::open(&store_path)?;
                eras::eras(&store, a, limits).await
            }
            Command::Seance(a) => {
                let store = strata_store::Store::open(&store_path)?;
                seance::seance(&store, a, limits).await
            }
            Command::Eval(a) => {
                let store = strata_store::Store::open(&store_path)?;
                eras::eval(&store, a, limits).await
            }
            Command::Doctor { name, json } => {
                let store = strata_store::Store::open(&store_path)?;
                commands::doctor(&store, &name, limits, json).await
            }
            Command::Schema {
                name,
                json,
                no_save,
                max_tables,
            } => {
                let store = strata_store::Store::open(&store_path)?;
                commands::schema(&store, &name, limits, json, !no_save, max_tables).await
            }
        }
    }
    .await;
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
