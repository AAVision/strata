//! `stratadb cw …`: CloudWatch from the terminal. Read-only; Insights needs --yes.

use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use stratadb_evidence_sources::redact::redact;
use stratadb_evidence_sources::{
    CommonFilter, Completeness, EvidenceSource, Level, QueryRequest, TimeRange,
};
use stratadb_incidents::{PageFilter, ResultSet};
use stratadb_source_cloudwatch::config::{connect, options_from_env};
use stratadb_source_cloudwatch::{
    CloudWatchSource, CwSourceConfig, InsightsPricing, discover, estimate_insights_cost, insights,
    profiles,
};
use tokio_util::sync::CancellationToken;

use crate::commands::CliError;

#[derive(Debug, Args)]
pub struct Target {
    /// AWS region, e.g. eu-west-1.
    #[arg(long, env = "AWS_REGION")]
    region: String,
    /// AWS profile (default credential chain if omitted).
    #[arg(long, env = "AWS_PROFILE")]
    profile: Option<String>,
    /// Role to assume (read-only role recommended).
    #[arg(long)]
    role_arn: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CwCommand {
    /// List AWS profiles found in ~/.aws (names only).
    Profiles,
    /// Check credentials and the DescribeLogGroups permission.
    Validate {
        #[command(flatten)]
        target: Target,
    },
    /// List log groups.
    Groups {
        #[command(flatten)]
        target: Target,
        /// Case-insensitive substring.
        #[arg(long)]
        pattern: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Fetch events (FilterLogEvents, no per-GB charge), group errors into incidents.
    Query {
        #[command(flatten)]
        target: Target,
        /// Log group (repeat for several).
        #[arg(long = "group", required = true)]
        groups: Vec<String>,
        /// How far back: 15m, 1h, 6h, 2d …
        #[arg(long, default_value = "1h")]
        since: String,
        /// CloudWatch filter pattern.
        #[arg(long)]
        pattern: Option<String>,
        /// Minimum level: warn or error.
        #[arg(long)]
        level: Option<String>,
        #[arg(long, default_value_t = 10_000)]
        max: usize,
        /// How many recent events to print.
        #[arg(long, default_value_t = 20)]
        events: usize,
        #[arg(long)]
        json: bool,
    },
    /// Logs Insights query (billed per GB scanned). Prints an estimate; runs only with --yes.
    Insights {
        #[command(flatten)]
        target: Target,
        #[arg(long = "group", required = true)]
        groups: Vec<String>,
        #[arg(long, default_value = "1h")]
        since: String,
        #[arg(long)]
        query: String,
        /// USD per GB scanned (verify for your region).
        #[arg(long, default_value_t = 0.005)]
        price: f64,
        /// Actually run the (billed) query.
        #[arg(long)]
        yes: bool,
    },
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Parse `15m`, `2h`, `3d`, `45s` into milliseconds.
pub fn parse_since(s: &str) -> Result<i64, CliError> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.len().saturating_sub(1));
    let n: i64 = num
        .parse()
        .map_err(|_| CliError::Usage(format!("bad duration '{s}' (use 15m, 2h, 3d)")))?;
    let mult = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => {
            return Err(CliError::Usage(format!(
                "bad duration unit in '{s}' (use s, m, h or d)"
            )));
        }
    };
    if n <= 0 || n > 400 * 24 {
        return Err(CliError::Usage(format!("duration '{s}' out of range")));
    }
    Ok(n * mult)
}

async fn api(t: &Target) -> Result<stratadb_source_cloudwatch::api::Api, CliError> {
    let cfg = CwSourceConfig {
        name: "cli".into(),
        profile: t.profile.clone(),
        region: t.region.clone(),
        role_arn: t.role_arn.clone(),
        credentials: stratadb_source_cloudwatch::config::CredentialMode::Chain,
    };
    let opts = options_from_env();
    if let Some(url) = &opts.endpoint_url {
        eprintln!(
            "note: STRATADB_CW_ENDPOINT is set; using the local mock at {url} (synthetic data)"
        );
    }
    connect(&cfg, &opts).await.map_err(CliError::Usage)
}

fn ts(ms: i64) -> String {
    let secs = ms / 1000;
    let rem = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub async fn run(cmd: CwCommand) -> Result<ExitCode, CliError> {
    match cmd {
        CwCommand::Profiles => {
            let p = profiles::list_profiles();
            if p.is_empty() {
                println!("no profiles found in ~/.aws/config or ~/.aws/credentials");
            }
            for name in p {
                println!("{name}");
            }
            Ok(ExitCode::SUCCESS)
        }
        CwCommand::Validate { target } => {
            let a = api(&target).await?;
            let v = discover::validate(&a).await;
            match &v.identity {
                Some(i) => println!("identity:  {} (account {})", i.arn, i.account),
                None => println!(
                    "identity:  ERROR {}",
                    v.identity_error.clone().unwrap_or_default()
                ),
            }
            if v.can_list_log_groups {
                println!(
                    "logs:DescribeLogGroups: OK (e.g. {})",
                    v.sample_groups.join(", ")
                );
                Ok(ExitCode::SUCCESS)
            } else {
                println!(
                    "logs:DescribeLogGroups: ERROR {}",
                    v.list_error.unwrap_or_default()
                );
                Ok(ExitCode::from(3))
            }
        }
        CwCommand::Groups {
            target,
            pattern,
            json,
        } => {
            let a = api(&target).await?;
            let (groups, truncated) = discover::list_log_groups(&a, pattern.as_deref(), 1000)
                .await
                .map_err(|e| CliError::Usage(e.to_string()))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&groups)?);
            } else {
                for g in &groups {
                    println!(
                        "{:<60} {:>10} {}",
                        g.name,
                        g.stored_bytes
                            .map(|b| format!("{:.1} MB", b as f64 / 1e6))
                            .unwrap_or_else(|| "?".into()),
                        g.retention_days
                            .map(|d| format!("{d}d"))
                            .unwrap_or_else(|| "never expires".into())
                    );
                }
                if truncated {
                    println!("(first 1000 shown; use --pattern)");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        CwCommand::Query {
            target,
            groups,
            since,
            pattern,
            level,
            max,
            events,
            json,
        } => {
            let a = api(&target).await?;
            let end = now_ms();
            let start = end - parse_since(&since)?;
            let min_level = match level.as_deref() {
                None => None,
                Some(l) => Some(
                    Level::parse(l)
                        .ok_or_else(|| CliError::Usage(format!("unknown level '{l}'")))?,
                ),
            };
            let src = CloudWatchSource::new("cli", a);
            let req = QueryRequest {
                streams: groups,
                range: TimeRange {
                    start_ms: start,
                    end_ms: end,
                },
                filter: CommonFilter {
                    min_level,
                    text: None,
                    native_pattern: pattern,
                },
                max_events: max.clamp(1, 100_000),
                max_api_calls: 2_000,
                max_duration_ms: 120_000,
            };
            let (tx, mut rx) =
                tokio::sync::mpsc::channel::<stratadb_evidence_sources::EventBatch>(8);
            let consumer = async move {
                let mut v = Vec::new();
                while let Some(b) = rx.recv().await {
                    v.extend(b);
                }
                v
            };
            let (outcome, collected) =
                tokio::join!(src.query(req, tx, CancellationToken::new()), consumer);
            let outcome = outcome.map_err(|e| CliError::Usage(e.to_string()))?;
            let post = CommonFilter {
                min_level,
                text: None,
                native_pattern: None,
            };
            let rs = ResultSet::build_filtered(collected, start, end, max.clamp(1, 100_000), &post);
            let an = rs.analysis();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "completeness": outcome.completeness, "stats": outcome.stats, "warnings": outcome.warnings,
                        "analysis": an, "recent": rs.page(&PageFilter::default(), 0, events).rows,
                    }))?
                );
                return Ok(ExitCode::SUCCESS);
            }
            let status = match &outcome.completeness {
                Completeness::Complete => "complete".to_owned(),
                Completeness::Truncated { limit } => format!("TRUNCATED: {limit}"),
                Completeness::Cancelled => "cancelled".to_owned(),
            };
            println!(
                "{} events, {} errors in {} incident(s), {} patterns · {status} · {} API calls in {} ms",
                rs.len(),
                an.error_events,
                an.incidents.len(),
                an.patterns.len(),
                outcome.stats.api_calls,
                outcome.stats.elapsed_ms
            );
            for w in &outcome.warnings {
                println!("warning: {w}");
            }
            if !an.incidents.is_empty() {
                println!("\nINCIDENTS (identical signatures grouped)");
                for i in an.incidents.iter().take(25) {
                    println!(
                        "  {:>7}  last {}  [{:?}] {}",
                        i.count,
                        ts(i.last_seen_ms),
                        i.category,
                        redact(&i.title)
                    );
                    if !i.request_ids.is_empty() {
                        println!(
                            "           request ids: {}",
                            i.request_ids
                                .iter()
                                .take(3)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                    }
                }
            }
            if !an.patterns.is_empty() {
                println!("\nTOP PATTERNS");
                for p in an.patterns.iter().take(10) {
                    println!("  {:>7}  {}", p.count, redact(&p.template));
                }
            }
            if events > 0 {
                println!("\nRECENT EVENTS (redacted)");
                for r in rs.page(&PageFilter::default(), 0, events).rows {
                    let lvl = r
                        .level
                        .map(|l| format!("{l:?}").to_uppercase())
                        .unwrap_or_else(|| "-".into());
                    println!(
                        "  {} {:<5} {}",
                        ts(r.timestamp_ms),
                        lvl,
                        r.preview.lines().next().unwrap_or("")
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        CwCommand::Insights {
            target,
            groups,
            since,
            query,
            price,
            yes,
        } => {
            let a = api(&target).await?;
            let end = now_ms();
            let start = end - parse_since(&since)?;
            let (all, _) = discover::list_log_groups(&a, None, 5000)
                .await
                .map_err(|e| CliError::Usage(e.to_string()))?;
            let infos: Vec<_> = all
                .into_iter()
                .filter(|g| groups.contains(&g.name))
                .collect();
            let est = estimate_insights_cost(
                &infos,
                TimeRange {
                    start_ms: start,
                    end_ms: end,
                },
                end,
                InsightsPricing {
                    usd_per_gb: price,
                    ..Default::default()
                },
            );
            println!(
                "Estimated cost: ${:.4} – ${:.4}\n{}",
                est.usd_low.unwrap_or(0.0),
                est.usd_high.unwrap_or(0.0),
                est.note
            );
            if !yes {
                println!("\nNot run. Add --yes to run this billed query.");
                return Ok(ExitCode::from(2));
            }
            let req = insights::InsightsRequest {
                groups: groups.clone(),
                range: TimeRange {
                    start_ms: start,
                    end_ms: end,
                },
                query: query.clone(),
                limit: 1000,
                usd_per_gb: price,
                poll_interval: Duration::from_millis(800),
                max_wait: Duration::from_secs(300),
            };
            let r = insights::run(&a, &req, CancellationToken::new())
                .await
                .map_err(|e| CliError::Usage(e.to_string()))?;
            println!(
                "\nstatus {} · {} rows · {:.1} MB scanned · actual cost ≈ ${:.4}",
                r.status,
                r.rows.len(),
                r.stats.bytes_scanned / 1e6,
                r.stats.usd_actual
            );
            println!("{}", r.columns.join(" | "));
            for row in r.rows.iter().take(200) {
                println!(
                    "{}",
                    r.columns
                        .iter()
                        .map(|c| redact(row.get(c).map(String::as_str).unwrap_or("")).into_owned())
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_since;

    #[test]
    fn durations() {
        assert_eq!(parse_since("15m").ok(), Some(900_000));
        assert_eq!(parse_since("2h").ok(), Some(7_200_000));
        assert_eq!(parse_since("3d").ok(), Some(259_200_000));
        assert!(parse_since("10x").is_err());
        assert!(parse_since("h").is_err());
        assert!(parse_since("0m").is_err());
    }
}
