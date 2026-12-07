//! Era detection (Dig Site engine).
//!
//! Pipeline (`docs/eras-design.md`): choose an ordering axis → plan windows →
//! sample each window with index range probes → reduce to fixed-size
//! summaries (keyed hashes, shapes, magnitudes, JSON keys; no raw values) →
//! per-feature change points with persistence and Benjamini–Hochberg control
//! → merge into table boundaries → refine by bisection → cluster cross-table
//! faults. Everything is INFERRED and template-worded; nothing states a cause.
#![forbid(unsafe_code)]

pub mod axis;
pub mod detect;
pub mod eval;
pub mod fault;
pub mod features;
pub mod fixture;
pub mod hash;
pub mod mem;
pub mod pg;
pub mod report;
pub mod scan;
mod serde_u64;
pub mod shape;
pub mod stats;
pub mod summary;
pub mod table;

use std::sync::Arc;

use futures::StreamExt;
use std::sync::atomic::AtomicBool;

use strata_pg_connector::explain::CostPolicy;
use strata_pg_connector::{ConnectorError, ReadOnlyPool};
use strata_profiler::schema::{CatalogSnapshot, Table};

pub use detect::{DetectParams, Sensitivity};
pub use hash::ValueHasher;
pub use report::EraReport;
pub use scan::ScanOptions;
pub use table::TableEras;

#[derive(Debug, thiserror::Error)]
pub enum ErasError {
    #[error(transparent)]
    Connector(#[from] ConnectorError),
    #[error("query rejected by the SQL guard: {0}")]
    Guard(#[from] strata_pg_connector::guard::GuardError),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

/// Columns analysed for a table: everything except the axis column, a
/// single-column primary key and unsupported types (bytea, tsvector, ...),
/// capped at [`scan::MAX_COLUMNS`]. Returns `(specs, skipped column notes)`.
pub fn columns_for(t: &Table, axis: &axis::Axis) -> (Vec<summary::ColumnSpec>, Vec<String>) {
    let mut specs = Vec::new();
    let mut skipped = Vec::new();
    for c in &t.columns {
        if c.name == axis.column || (t.primary_key.len() == 1 && t.primary_key[0] == c.name) {
            continue;
        }
        match summary::ColKind::from_pg_type(&c.data_type) {
            Some(kind) if specs.len() < scan::MAX_COLUMNS => specs.push(summary::ColumnSpec {
                name: c.name.clone(),
                kind,
            }),
            Some(_) => skipped.push(format!(
                "{}: over the {}-column cap",
                c.name,
                scan::MAX_COLUMNS
            )),
            None => skipped.push(format!(
                "{}: type {} is not summarised",
                c.name, c.data_type
            )),
        }
    }
    (specs, skipped)
}

/// Options for a database scan.
#[derive(Debug, Clone)]
pub struct DbScan {
    pub scan: ScanOptions,
    /// `schema.table` names to scan; empty = all ordinary tables in the snapshot.
    pub tables: Vec<String>,
    /// Per-table axis overrides: `schema.table` → column.
    pub axis_overrides: Vec<(String, String)>,
    pub cost: CostPolicy,
    /// Shown in reports (connection name). Never a URL with a password.
    pub source_label: String,
    pub fault_tolerance_us: Option<i64>,
}

/// Progress events for a database scan.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScanEvent {
    /// The scan moved to a new stage (shown as steps in the UI).
    Phase { phase: ScanPhase },
    TableStarted {
        table: String,
        index: usize,
        total: usize,
    },
    Windows {
        table: String,
        done: usize,
        total: usize,
    },
    TableDone {
        table: String,
        boundaries: usize,
        skipped: Option<String>,
    },
}

/// Stages of a scan, in order. `Catalog` and `Save` are emitted by the caller
/// (catalog discovery and report storage happen outside this crate).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanPhase {
    Catalog,
    Sample,
    Compare,
    Save,
}

/// Scan tables of a catalog snapshot and build a report.
pub async fn scan_database(
    pool: &ReadOnlyPool,
    snapshot: &CatalogSnapshot,
    opts: &DbScan,
    hasher: &ValueHasher,
    cancel: Option<Arc<AtomicBool>>,
    on_event: &(dyn Fn(ScanEvent) + Send + Sync),
) -> Result<EraReport, ErasError> {
    let selected: Vec<&Table> = snapshot
        .tables
        .iter()
        .filter(|t| t.kind == "r" || t.kind == "p")
        .filter(|t| opts.tables.is_empty() || opts.tables.contains(&t.qualified_name()))
        .collect();
    // Tables are scanned PARALLEL_TABLES at a time (the default pool has two
    // connections); results keep the catalog order.
    let total = selected.len();
    on_event(ScanEvent::Phase {
        phase: ScanPhase::Sample,
    });
    // Boxed with an explicit `Send` type: an `async move` closure here trips
    // rustc's higher-ranked lifetime inference when the caller needs `Send`.
    type TableFut<'a> = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<TableEras, ErasError>> + Send + 'a>,
    >;
    let mut scans: Vec<TableFut<'_>> = Vec::with_capacity(total);
    for (i, t) in selected.iter().enumerate() {
        scans.push(Box::pin(scan_one(
            pool,
            t,
            i,
            total,
            opts,
            hasher,
            cancel.clone(),
            on_event,
        )));
    }
    let tables: Vec<TableEras> = futures::stream::iter(scans)
        .buffered(PARALLEL_TABLES)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    on_event(ScanEvent::Phase {
        phase: ScanPhase::Compare,
    });
    Ok(finish_report(
        opts.source_label.clone(),
        opts.scan.clone(),
        tables,
        opts.fault_tolerance_us,
    ))
}

/// Tables scanned concurrently by [`scan_database`].
pub const PARALLEL_TABLES: usize = 2;

#[allow(clippy::too_many_arguments)]
async fn scan_one(
    pool: &ReadOnlyPool,
    t: &Table,
    i: usize,
    total: usize,
    opts: &DbScan,
    hasher: &ValueHasher,
    cancel: Option<Arc<AtomicBool>>,
    on_event: &(dyn Fn(ScanEvent) + Send + Sync),
) -> Result<TableEras, ErasError> {
    let name = t.qualified_name();
    on_event(ScanEvent::TableStarted {
        table: name.clone(),
        index: i,
        total,
    });
    let override_col = opts
        .axis_overrides
        .iter()
        .find(|(tn, _)| tn == &name)
        .map(|(_, c)| c.as_str());
    // Probe for UUIDv7 keys only when the table has no other usable axis.
    let v7 = if axis::choose(t, override_col, None).is_ok() {
        None
    } else {
        match pg::uuid_pk_is_v7(pool, t).await {
            Ok(v) => v,
            Err(ErasError::Cancelled) => return Err(ErasError::Cancelled),
            Err(_) => None,
        }
    };
    let result = match axis::choose(t, override_col, v7) {
        Err(no) => TableEras::skipped(&name, None, no.reason),
        Ok(ax) if !ax.indexed => TableEras::skipped(
            &name,
            Some(ax.clone()),
            format!(
                "no index starts with axis column {}: sampled mode needs index range probes (tablesample mode is not implemented yet)",
                ax.column
            ),
        ),
        Ok(ax) => {
            let (specs, skipped_cols) = columns_for(t, &ax);
            let mut src = pg::PgTableSource::new(pool, t, ax.clone(), specs, opts.cost);
            let progress = |done: usize, total: usize| {
                on_event(ScanEvent::Windows {
                    table: name.clone(),
                    done,
                    total,
                });
            };
            match scan::scan_table(
                &name,
                &ax,
                &mut src,
                &opts.scan,
                hasher,
                cancel.clone(),
                Some(&progress),
            )
            .await
            {
                Ok(mut te) => {
                    te.notes.extend(skipped_cols);
                    te.notes.push(format!("{} queries", src.queries));
                    if let Some(why) = &src.batch_fallback {
                        te.notes.push(format!(
                            "batched sampling was refused ({why}); this table was sampled one range per query (slower, same result)"
                        ));
                    }
                    te
                }
                Err(ErasError::Cancelled) => return Err(ErasError::Cancelled),
                Err(e) => TableEras::skipped(&name, Some(ax), format!("scan failed: {e}")),
            }
        }
    };
    on_event(ScanEvent::TableDone {
        table: name.clone(),
        boundaries: result.boundaries.len(),
        skipped: result.skipped.clone(),
    });
    Ok(result)
}

/// Faults, claims and caveats for a set of scanned tables.
pub fn finish_report(
    source: String,
    options: ScanOptions,
    tables: Vec<TableEras>,
    tolerance: Option<i64>,
) -> EraReport {
    let faults = fault::find(&tables, tolerance);
    let claims = report::claims(&tables, &faults);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    EraReport {
        report_version: report::REPORT_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").into(),
        source,
        generated_at: axis::format_micros(now),
        options,
        tables,
        faults,
        claims,
        caveats: report::default_caveats(),
    }
}

/// Scan in-memory fixture tables (offline evaluation).
pub async fn scan_fixture(
    tables: &mut [fixture::FixtureTable],
    opts: &ScanOptions,
    hasher: &ValueHasher,
) -> Result<EraReport, ErasError> {
    scan_fixture_with_events(tables, opts, hasher, &|_| {}).await
}

/// [`scan_fixture`] with the same progress events as a database scan.
pub async fn scan_fixture_with_events(
    tables: &mut [fixture::FixtureTable],
    opts: &ScanOptions,
    hasher: &ValueHasher,
    on_event: &(dyn Fn(ScanEvent) + Send + Sync),
) -> Result<EraReport, ErasError> {
    let total = tables.len();
    on_event(ScanEvent::Phase {
        phase: ScanPhase::Sample,
    });
    let mut out = Vec::new();
    for (i, t) in tables.iter_mut().enumerate() {
        on_event(ScanEvent::TableStarted {
            table: t.name.clone(),
            index: i,
            total,
        });
        let name = t.name.clone();
        let progress = |done: usize, total: usize| {
            on_event(ScanEvent::Windows {
                table: name.clone(),
                done,
                total,
            });
        };
        let te = match &t.axis {
            Err(no) => TableEras::skipped(&t.name, None, no.reason.clone()),
            Ok(ax) => {
                scan::scan_table(
                    &t.name,
                    ax,
                    &mut t.source,
                    opts,
                    hasher,
                    None,
                    Some(&progress),
                )
                .await?
            }
        };
        on_event(ScanEvent::TableDone {
            table: te.table.clone(),
            boundaries: te.boundaries.len(),
            skipped: te.skipped.clone(),
        });
        out.push(te);
    }
    on_event(ScanEvent::Phase {
        phase: ScanPhase::Compare,
    });
    Ok(finish_report(
        "offline fixture (in-memory, no database)".into(),
        opts.clone(),
        out,
        None,
    ))
}
