//! `stratadb seance`: the biography of one row.

use std::process::ExitCode;

use clap::Args;
use stratadb_eras::{EraReport, ValueHasher};
use stratadb_pg_connector::SessionLimits;
use stratadb_profiler::schema::DiscoverOptions;
use stratadb_store::{Store, repo};

use crate::commands::{CliError, open_pool};

#[derive(Debug, Args)]
pub struct SeanceArgs {
    /// Saved connection name.
    pub name: String,
    /// schema.table
    pub table: String,
    /// Primary-key value(s), in key-column order.
    #[arg(required = true)]
    pub pk: Vec<String>,
    /// Print the full biography as JSON (values masked).
    #[arg(long)]
    pub json: bool,
}

/// Latest saved era report for a connection, if any.
pub fn latest_era_report(store: &Store, connection_id: &str) -> Option<EraReport> {
    let id = connection_id.to_owned();
    let metas = store
        .read(move |c| repo::list_era_reports(c, &id, 1))
        .ok()?;
    let rid = metas.first()?.id.clone();
    let json = store
        .read(move |c| repo::get_era_report_json(c, &rid))
        .ok()??;
    serde_json::from_str(&json).ok()
}

pub async fn seance(
    store: &Store,
    a: SeanceArgs,
    limits: SessionLimits,
) -> Result<ExitCode, CliError> {
    let (rec, pool) = open_pool(store, &a.name, limits).await?;
    let snap = stratadb_profiler::discover(&pool, DiscoverOptions::default()).await?;
    let report = latest_era_report(store, &rec.id);
    let hasher = stratadb_store::secrets::value_hash_key().and_then(|k| ValueHasher::from_hex(&k));
    let req = stratadb_seance::Request::new(a.table.clone(), a.pk.clone());
    let bio = stratadb_seance::summon(&pool, &snap, &req, report.as_ref(), hasher.as_ref())
        .await
        .map_err(|e| CliError::Usage(e.to_string()))?;
    pool.close().await;
    if a.json {
        println!("{}", serde_json::to_string_pretty(&bio)?);
        return Ok(ExitCode::SUCCESS);
    }
    if !bio.found {
        println!(
            "No row in {} with primary key {}.",
            a.table,
            a.pk.join(", ")
        );
        return Ok(ExitCode::from(4));
    }
    println!(
        "Séance: {} {}",
        bio.table,
        bio.pk
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "  ({} queries, {} ms)\n",
        bio.stats.queries, bio.stats.millis
    );
    println!("Fields (masked):");
    for f in &bio.fields {
        println!("  {:<24} {}", f.name, f.masked);
    }
    if let Some(r) = &bio.reliability {
        println!(
            "\nxmin {} · class {:?}: {}",
            bio.xmin.clone().unwrap_or_default(),
            r.class,
            r.reason
        );
    }
    println!(
        "commit timestamp: {}",
        bio.commit_ts
            .clone()
            .unwrap_or_else(|| bio.commit_ts_note.clone())
    );
    if !bio.timeline.is_empty() {
        println!("\nTimeline:");
        for e in &bio.timeline {
            println!(
                "  [{:?}] {:<32} {}",
                e.status,
                e.at.clone().unwrap_or_else(|| "(no time)".into()),
                e.label
            );
        }
    }
    println!("\nClaims:");
    for c in &bio.claims {
        println!(
            "  [{:?}{}] {}",
            c.status,
            if c.status == stratadb_core::Status::Inferred {
                format!(" {:.2}", c.confidence.value())
            } else {
                String::new()
            },
            c.statement
        );
    }
    if !bio.not_checked.is_empty() {
        println!("\nNot checked:");
        for n in &bio.not_checked {
            println!("  {} {} ({}): {}", n.relation, n.table, n.via, n.reason);
        }
    }
    for s in &bio.siblings {
        println!("\nsibling check {}: {}", s.child_table, s.reason);
    }
    for e in &bio.eras {
        println!(
            "era {} {}: {} ({})",
            e.boundary, e.side, e.convention, e.note
        );
    }
    println!("\nLimits:");
    for l in &bio.limits {
        println!("  - {l}");
    }
    Ok(ExitCode::SUCCESS)
}
