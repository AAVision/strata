//! Séance: the biography of one row, reconstructed from the database alone
//! (`docs/seance-design.md`). Read-only, bounded, and explicit about what it
//! could not check.
//!
//! Raw row values live only in memory for the duration of a call: the
//! [`Biography`] carries masked display values, and [`reveal`] re-fetches a
//! single field on request. Nothing here writes to the local store.
#![forbid(unsafe_code)]

pub mod doctor;
pub mod find;
pub mod logic;
pub mod mask;
pub mod sql;

use std::collections::HashMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use strata_core::{Claim, ClaimBuilder, ClaimKind, Confidence, Evidence, LimitCode, Subject};
use strata_eras::axis::{self, AxisKind, parse_pg_timestamp, uuidv7_millis};
use strata_eras::{EraReport, ValueHasher};
use strata_pg_connector::explain::{CostPolicy, fetch_all_checked};
use strata_pg_connector::{Bind, ConnectorError, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Column, Table};

pub use logic::{EraMembership, Reliability, SiblingCheck, XminClass};

#[derive(Debug, thiserror::Error)]
pub enum SeanceError {
    #[error(transparent)]
    Connector(#[from] ConnectorError),
    #[error("query rejected by the SQL guard: {0}")]
    Guard(#[from] strata_pg_connector::guard::GuardError),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    /// `schema.table`
    pub table: String,
    /// Primary-key values in key-column order (as text).
    pub pk: Vec<String>,
    #[serde(default = "default_neighbours")]
    pub neighbours_each_side: i64,
    #[serde(default = "default_child_rows")]
    pub max_child_rows: i64,
    #[serde(default = "default_child_tables")]
    pub max_child_tables: usize,
}

fn default_neighbours() -> i64 {
    100
}
fn default_child_rows() -> i64 {
    50
}
fn default_child_tables() -> usize {
    20
}

impl Request {
    pub fn new(table: impl Into<String>, pk: Vec<String>) -> Self {
        Self {
            table: table.into(),
            pk,
            neighbours_each_side: default_neighbours(),
            max_child_rows: default_child_rows(),
            max_child_tables: default_child_tables(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub data_type: String,
    pub masked: String,
    pub is_null: bool,
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Linked {
    /// `parent`, `child`, `implicit_parent`, `implicit_child`
    pub relation: String,
    pub table: String,
    /// Constraint name, or the column pair for implicit links.
    pub via: String,
    /// Key of the linked row (its primary key, or the referenced value).
    pub key: String,
    pub exists: bool,
    pub xmin: Option<String>,
    pub same_xmin: bool,
    pub axis_column: Option<String>,
    pub axis_value: Option<String>,
    pub status: strata_core::Status,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotChecked {
    pub relation: String,
    pub table: String,
    pub via: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEvent {
    pub at: Option<String>,
    pub at_us: Option<i64>,
    pub label: String,
    pub status: strata_core::Status,
    pub source: String,
}

/// A log or trace record whose extracted ids match this row (Phase 5e).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mention {
    pub source_id: String,
    pub event_id: String,
    pub ts_ms: i64,
    pub level: Option<String>,
    /// Redacted first line of the message.
    pub preview: String,
    /// The field or pattern the id came from (`order_id`, `order_id text`).
    pub via: String,
    pub weak_id: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    pub queries: u32,
    pub millis: u64,
    pub truncated: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Biography {
    pub table: String,
    pub pk: Vec<(String, String)>,
    pub found: bool,
    pub fields: Vec<Field>,
    pub xmin: Option<String>,
    pub commit_ts: Option<String>,
    pub commit_ts_note: String,
    pub reliability: Option<Reliability>,
    pub links: Vec<Linked>,
    pub not_checked: Vec<NotChecked>,
    pub mates: Vec<String>,
    pub siblings: Vec<SiblingCheck>,
    pub eras: Vec<EraMembership>,
    pub timeline: Vec<TimelineEvent>,
    pub claims: Vec<Claim>,
    pub limits: Vec<String>,
    pub stats: Stats,
    /// Log/trace records mentioning this row, from result sets open in the app.
    #[serde(default)]
    pub mentions: Vec<Mention>,
}

impl Biography {
    /// Add evidence records that mention this row: timeline entries (OBSERVED:
    /// the id string matched) and one INFERRED claim (the id→table mapping is a guess).
    pub fn attach_mentions(&mut self, mut mentions: Vec<Mention>, mapping_note: &str) {
        if mentions.is_empty() {
            return;
        }
        mentions.sort_by_key(|m| m.ts_ms);
        mentions.truncate(200);
        for m in mentions.iter().take(50) {
            self.timeline.push(TimelineEvent {
                at: Some(axis::format_micros(m.ts_ms * 1000)),
                at_us: Some(m.ts_ms * 1000),
                label: format!("{} record: {}", m.source_id, m.preview),
                status: strata_core::Status::Observed,
                source: format!("{} via {}", m.event_id, m.via),
            });
        }
        self.timeline.sort_by_key(|e| e.at_us.unwrap_or(i64::MAX));
        let (schema, table) = self
            .table
            .split_once('.')
            .map_or((String::new(), self.table.clone()), |(a, b)| {
                (a.to_owned(), b.to_owned())
            });
        let weak = mentions.iter().any(|m| m.weak_id);
        let mut b = ClaimBuilder::inferred(
            ClaimKind::EvidenceLink,
            Subject::Row {
                schema,
                table,
                pk: self
                    .pk
                    .iter()
                    .map(|p| p.1.clone())
                    .collect::<Vec<_>>()
                    .join(","),
            },
            Confidence::clamped(if weak { 0.5 } else { 0.75 }),
            "seance.evidence",
        )
        .param("source", format!("{} evidence record(s)", mentions.len()))
        .param(
            "record",
            mentions
                .first()
                .map(|m| m.event_id.clone())
                .unwrap_or_default(),
        )
        .param(
            "row",
            format!(
                "{} {}",
                self.table,
                self.pk
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .param("via", mapping_note)
        .evidence(Evidence::Aggregate {
            query_id: "seance.mentions".into(),
            metric: "records".into(),
            value: mentions.len() as f64,
        })
        .caveat(LimitCode::LogsOnlyWhatWasLogged);
        if weak {
            b = b.caveat(LimitCode::WeakId);
            self.limits.push("Some log ids are short integers (weak ids): a match can be a collision with an unrelated number.".into());
        }
        if let Ok(c) = b.build() {
            self.claims.push(c);
        }
        self.mentions = mentions;
    }
}

struct Ctx<'a> {
    pool: &'a ReadOnlyPool,
    queries: u32,
    cost: CostPolicy,
}

impl Ctx<'_> {
    async fn rows(
        &mut self,
        id: &'static str,
        sql: String,
        binds: Vec<Bind>,
        checked: bool,
    ) -> Result<Vec<strata_pg_connector::PgRow>, SeanceError> {
        let mut q = GuardedQuery::new(id, sql)?;
        for b in binds {
            q = q.bind(b);
        }
        let mut tx = self.pool.begin().await?;
        let r = if checked {
            fetch_all_checked(&mut tx, &q, &self.cost).await
        } else {
            tx.fetch_all(&q).await
        };
        tx.finish().await?;
        self.queries += 1 + u32::from(checked);
        Ok(r?)
    }
}

fn text(r: &strata_pg_connector::PgRow, i: usize) -> Option<String> {
    r.try_get::<Option<String>, _>(i).ok().flatten()
}

fn find_table<'a>(snap: &'a CatalogSnapshot, qualified: &str) -> Option<&'a Table> {
    snap.tables.iter().find(|t| t.qualified_name() == qualified)
}

fn leading_index(t: &Table, cols: &[String]) -> bool {
    t.indexes.iter().any(|i| {
        i.valid
            && !i.partial
            && i.key_columns.len() >= cols.len()
            && i.key_columns[..cols.len()] == *cols
    })
}

fn axis_of(t: &Table) -> Option<axis::Axis> {
    axis::choose(t, None, None)
        .ok()
        .filter(|a| a.kind == AxisKind::Timestamp)
}

fn axis_us(kind: AxisKind, v: &str) -> Option<i64> {
    match kind {
        AxisKind::Timestamp => parse_pg_timestamp(v),
        AxisKind::Uuidv7 => uuidv7_millis(v).map(|m| m * 1000),
        AxisKind::Serial => v.trim().parse().ok(),
    }
}

fn singular(name: &str) -> String {
    let n = strata_evidence_sources::ids::snake(name);
    if let Some(stem) = n.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = n.strip_suffix("sses") {
        format!("{stem}ss")
    } else if n.ends_with("ss") || n.ends_with("us") || n.ends_with("is") {
        n
    } else if let Some(stem) = n.strip_suffix('s') {
        stem.to_owned()
    } else {
        n
    }
}

/// Entity names a column could use for rows of table `name`
/// (`categories` → `category`, `OrderItems` → `order_item`, `tbl_user` → `user`).
fn entity_names(name: &str) -> Vec<String> {
    let mut v = vec![singular(name), strata_evidence_sources::ids::snake(name)];
    for p in ["tbl_", "tb_", "t_", "app_"] {
        if let Some(rest) = v[0].clone().strip_prefix(p) {
            v.push(rest.to_owned());
        }
    }
    v
}

/// Same type, or both integers (`integer` columns often reference `bigint` keys).
fn compatible_types(a: &str, b: &str) -> bool {
    let int = |t: &str| matches!(t, "smallint" | "integer" | "bigint");
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    a == b || (int(&a) && int(&b))
}

/// Fetch one field of one row, unmasked, for an explicit user reveal. Never stored.
pub async fn reveal(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    table: &str,
    pk: &[String],
    column: &str,
) -> Result<Option<String>, SeanceError> {
    let t = find_table(snap, table)
        .ok_or_else(|| SeanceError::Invalid(format!("table {table} not found")))?;
    let c = sql::col(t, column)
        .ok_or_else(|| SeanceError::Invalid(format!("column {column} not found")))?;
    let pk_cols: Vec<&Column> = t
        .primary_key
        .iter()
        .filter_map(|k| sql::col(t, k))
        .collect();
    if pk_cols.len() != pk.len() || pk_cols.is_empty() {
        return Err(SeanceError::Invalid(
            "primary key values do not match the key columns".into(),
        ));
    }
    let wh: Vec<String> = pk_cols
        .iter()
        .enumerate()
        .map(|(i, k)| sql::eq(k, i + 1))
        .collect();
    let q = format!(
        "SELECT {} FROM {} WHERE {} LIMIT 1",
        sql::value_expr(c),
        sql::rel(&t.schema, &t.name),
        wh.join(" AND ")
    );
    let mut ctx = Ctx {
        pool,
        queries: 0,
        cost: CostPolicy::default(),
    };
    let rows = ctx
        .rows(
            "seance.reveal",
            q,
            pk.iter().map(|v| Bind::Text(v.clone())).collect(),
            false,
        )
        .await?;
    Ok(rows.first().and_then(|r| text(r, 0)))
}

/// Build the biography of one row.
pub async fn summon(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    req: &Request,
    eras: Option<&EraReport>,
    hasher: Option<&ValueHasher>,
) -> Result<Biography, SeanceError> {
    let started = Instant::now();
    let t = find_table(snap, &req.table).ok_or_else(|| {
        SeanceError::Invalid(format!(
            "table {} not found in the catalog snapshot",
            req.table
        ))
    })?;
    if t.primary_key.is_empty() {
        return Err(SeanceError::Invalid(format!(
            "{} has no primary key; Séance needs one to identify a row",
            req.table
        )));
    }
    let pk_cols: Vec<&Column> = t
        .primary_key
        .iter()
        .filter_map(|k| sql::col(t, k))
        .collect();
    if pk_cols.len() != req.pk.len() {
        return Err(SeanceError::Invalid(format!(
            "{} has a {}-column primary key ({}); got {} value(s)",
            req.table,
            pk_cols.len(),
            t.primary_key.join(", "),
            req.pk.len()
        )));
    }
    let mut ctx = Ctx {
        pool,
        queries: 0,
        cost: CostPolicy {
            max_total_cost: 50_000.0,
            ..CostPolicy::default()
        },
    };
    let mut limits = vec![
        "xmin is the transaction that wrote this tuple version: after an UPDATE that is the updater, not the inserter.".to_owned(),
        "Absence of a linked row is reported only where it was checked; unindexed relationships are not scanned.".to_owned(),
    ];
    let mut truncated = Vec::new();
    let mut claims = Vec::new();
    let (schema, tname) = (t.schema.clone(), t.name.clone());
    let row_label = format!(
        "{}({})",
        req.table,
        t.primary_key
            .iter()
            .zip(&req.pk)
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let subject = Subject::Row {
        schema: schema.clone(),
        table: tname.clone(),
        pk: req.pk.join(","),
    };
    let row_ref = Evidence::RowReference {
        schema: schema.clone(),
        table: tname.clone(),
        pk: req.pk.join(","),
    };

    // 1. The row.
    let rows = ctx
        .rows(
            "seance.row",
            sql::fetch_row(t, &pk_cols),
            req.pk.iter().map(|v| Bind::Text(v.clone())).collect(),
            false,
        )
        .await?;
    let Some(r) = rows.first() else {
        let ab = ClaimBuilder::inferred(
            ClaimKind::RowBiographyEvent,
            subject,
            Confidence::clamped(0.9),
            "seance",
        )
        .param("row", &row_label)
        .param("event", "no row with this primary key was found")
        .param("source", "primary-key lookup")
        .evidence(Evidence::Absence {
            what: row_label.clone(),
            searched: format!("{} by primary key", req.table),
        });
        if let Ok(c) = ab.build() {
            claims.push(c);
        }
        return Ok(Biography {
            table: req.table.clone(),
            pk: t
                .primary_key
                .iter()
                .cloned()
                .zip(req.pk.iter().cloned())
                .collect(),
            found: false,
            fields: Vec::new(),
            xmin: None,
            commit_ts: None,
            commit_ts_note: String::new(),
            reliability: None,
            links: Vec::new(),
            not_checked: Vec::new(),
            mates: Vec::new(),
            siblings: Vec::new(),
            eras: Vec::new(),
            timeline: Vec::new(),
            claims,
            limits,
            mentions: Vec::new(),
            stats: Stats {
                queries: ctx.queries,
                millis: started.elapsed().as_millis() as u64,
                truncated,
            },
        });
    };
    let xmin = text(r, 0).unwrap_or_default();
    let xmin_age: Option<i64> = r.try_get::<Option<i64>, _>(1).ok().flatten();
    let values: HashMap<String, Option<String>> = t
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.name.clone(), text(r, i + 2)))
        .collect();
    let fields: Vec<Field> = t
        .columns
        .iter()
        .map(|c| {
            let v = values.get(&c.name).cloned().flatten();
            Field {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                masked: mask::mask(&c.name, v.as_deref()),
                is_null: v.is_none(),
                sensitive: mask::sensitive_name(&c.name),
            }
        })
        .collect();
    if let Ok(c) = ClaimBuilder::observed(ClaimKind::RowBiographyEvent, subject.clone(), "seance")
        .param("row", &row_label)
        .param(
            "event",
            format!("row exists; this tuple version was written by transaction {xmin}"),
        )
        .param("source", "primary-key lookup")
        .evidence(row_ref.clone())
        .caveat(LimitCode::XminLastWriter)
        .build()
    {
        claims.push(c);
    }

    // 2. Commit timestamp of the last writer.
    let mut commit_ts = None;
    let commit_ts_note;
    let track = ctx
        .rows(
            "seance.track_commit_ts",
            sql::TRACK_COMMIT_TS.into(),
            vec![],
            false,
        )
        .await?;
    if track.first().and_then(|r| text(r, 0)).as_deref() == Some("on") {
        match ctx
            .rows(
                "seance.commit_ts",
                sql::COMMIT_TS.into(),
                vec![Bind::Text(xmin.clone())],
                false,
            )
            .await
        {
            Ok(rows) => {
                commit_ts = rows.first().and_then(|r| text(r, 0));
                commit_ts_note = if commit_ts.is_some() {
                    "pg_xact_commit_timestamp(xmin)".into()
                } else {
                    "track_commit_timestamp is on, but no timestamp is recorded for this transaction (older than when tracking started, or frozen)".into()
                };
            }
            Err(e) => commit_ts_note = format!("commit timestamp unavailable: {e}"),
        }
    } else {
        commit_ts_note =
            "track_commit_timestamp is off: commit times are not recorded by the server".into();
        limits.push("No commit timestamps (track_commit_timestamp = off).".into());
    }

    // 3. xmin reliability from PK neighbours (single-column keys only).
    let mut neighbour_keys: Vec<String> = Vec::new();
    let mut neighbour_xmins: Vec<String> = Vec::new();
    if let [pk] = pk_cols.as_slice() {
        for after in [false, true] {
            let rows = ctx
                .rows(
                    "seance.neighbours",
                    sql::neighbours(t, pk, after),
                    vec![
                        Bind::Text(req.pk[0].clone()),
                        Bind::I64(req.neighbours_each_side),
                    ],
                    false,
                )
                .await?;
            for r in rows {
                if let (Some(x), Some(k)) = (text(&r, 0), text(&r, 1)) {
                    neighbour_xmins.push(x);
                    neighbour_keys.push(k);
                }
            }
        }
    } else {
        limits.push(
            "Composite primary key: neighbour-based xmin reliability and peer checks are skipped."
                .into(),
        );
    }
    let reliability = logic::classify_xmin(&xmin, xmin_age, t.frozen_xid_age, &neighbour_xmins);
    let mates_ok = reliability.class.mates_allowed();

    // 4. Declared parents.
    let mut links: Vec<Linked> = Vec::new();
    let mut not_checked: Vec<NotChecked> = Vec::new();
    for fk in &t.foreign_keys {
        let vals: Vec<Option<String>> = fk
            .columns
            .iter()
            .map(|c| values.get(c).cloned().flatten())
            .collect();
        if vals.iter().any(Option::is_none) {
            continue; // NULL foreign key: no parent expected.
        }
        let parent_name = format!("{}.{}", fk.ref_schema, fk.ref_table);
        let Some(pt) = find_table(snap, &parent_name) else {
            not_checked.push(NotChecked {
                relation: "parent".into(),
                table: parent_name,
                via: fk.name.clone(),
                reason: "parent table not in the catalog snapshot".into(),
            });
            continue;
        };
        let ref_cols: Vec<&Column> = fk
            .ref_columns
            .iter()
            .filter_map(|c| sql::col(pt, c))
            .collect();
        let pax = axis_of(pt);
        let mut show: Vec<&Column> = pt
            .primary_key
            .iter()
            .filter_map(|c| sql::col(pt, c))
            .collect();
        if let Some(a) = &pax
            && let Some(c) = sql::col(pt, &a.column)
        {
            show.push(c);
        }
        let mut binds: Vec<Bind> = vals
            .iter()
            .map(|v| Bind::Text(v.clone().unwrap_or_default()))
            .collect();
        binds.push(Bind::I64(1));
        let rows = ctx
            .rows(
                "seance.parent",
                sql::lookup(pt, &ref_cols, &show),
                binds,
                false,
            )
            .await?;
        let key = vals
            .iter()
            .map(|v| v.clone().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",");
        let found = rows.first();
        let pk_n = pt.primary_key.len();
        let link = Linked {
            relation: "parent".into(),
            table: parent_name.clone(),
            via: fk.name.clone(),
            key: found
                .map(|r| {
                    (0..pk_n)
                        .filter_map(|i| text(r, i + 1))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or(key.clone()),
            exists: found.is_some(),
            xmin: found.and_then(|r| text(r, 0)),
            same_xmin: found.and_then(|r| text(r, 0)).as_deref() == Some(xmin.as_str()),
            axis_column: pax.as_ref().map(|a| a.column.clone()),
            axis_value: pax.as_ref().and(found).and_then(|r| text(r, pk_n + 1)),
            status: strata_core::Status::Observed,
        };
        let event = if link.exists {
            format!("references {parent_name} row {} via {}", link.key, fk.name)
        } else {
            format!(
                "references {parent_name} key {key} via {}, but no such row exists{}",
                fk.name,
                if fk.validated {
                    ""
                } else {
                    " (the constraint is NOT VALID)"
                }
            )
        };
        if let Ok(c) =
            ClaimBuilder::observed(ClaimKind::RowBiographyEvent, subject.clone(), "seance")
                .param("row", &row_label)
                .param("event", &event)
                .param("source", "foreign-key lookup")
                .evidence(Evidence::RowReference {
                    schema: pt.schema.clone(),
                    table: pt.name.clone(),
                    pk: link.key.clone(),
                })
                .build()
        {
            claims.push(c);
        }
        links.push(link);
    }

    // 5. Declared children (indexed only) and 6. implicit links.
    let my_pk_vals: Vec<String> = req.pk.clone();
    let mut child_specs: Vec<(&Table, Vec<String>, String, bool)> = Vec::new(); // (table, fk cols, via, implicit)
    for ct in &snap.tables {
        for fk in &ct.foreign_keys {
            if fk.ref_schema == t.schema
                && fk.ref_table == t.name
                && fk.ref_columns == t.primary_key
            {
                child_specs.push((ct, fk.columns.clone(), fk.name.clone(), false));
            }
        }
    }
    if let [pk] = t.primary_key.as_slice()
        && let Some(pkc) = sql::col(t, pk)
    {
        let names = entity_names(&t.name);
        for ct in &snap.tables {
            if ct.qualified_name() == t.qualified_name() {
                continue;
            }
            for c in &ct.columns {
                // `order_id`, `orderId`, `OrderID` naming this table, with a compatible type.
                let names_me = strata_evidence_sources::ids::entity_from_key(&c.name)
                    .is_some_and(|e| names.contains(&e));
                if !names_me || !compatible_types(&pkc.data_type, &c.data_type) {
                    continue;
                }
                let declared = ct
                    .foreign_keys
                    .iter()
                    .any(|f| f.columns.len() == 1 && f.columns[0] == c.name);
                if !declared {
                    child_specs.push((
                        ct,
                        vec![c.name.clone()],
                        format!("{}.{} (no constraint)", ct.name, c.name),
                        true,
                    ));
                }
            }
        }
    }
    if child_specs.len() > req.max_child_tables {
        truncated.push(format!(
            "{} child tables, only the first {} checked",
            child_specs.len(),
            req.max_child_tables
        ));
        child_specs.truncate(req.max_child_tables);
    }
    let mut row_child_tables: Vec<String> = Vec::new();
    let mut checkable_children: Vec<(&Table, &Column)> = Vec::new();
    for (ct, cols, via, implicit) in &child_specs {
        let relation = if *implicit { "implicit_child" } else { "child" };
        if !leading_index(ct, cols) {
            not_checked.push(NotChecked {
                relation: relation.into(),
                table: ct.qualified_name(),
                via: via.clone(),
                reason: format!("no index starts with ({}); a lookup would scan the table, so it is not checked", cols.join(", ")),
            });
            continue;
        }
        let fk_cols: Vec<&Column> = cols.iter().filter_map(|c| sql::col(ct, c)).collect();
        let cax = axis_of(ct);
        let mut show: Vec<&Column> = ct
            .primary_key
            .iter()
            .filter_map(|c| sql::col(ct, c))
            .collect();
        if let Some(a) = &cax
            && let Some(c) = sql::col(ct, &a.column)
        {
            show.push(c);
        }
        let mut binds: Vec<Bind> = my_pk_vals.iter().map(|v| Bind::Text(v.clone())).collect();
        binds.push(Bind::I64(req.max_child_rows + 1));
        let rows = ctx
            .rows(
                "seance.children",
                sql::lookup(ct, &fk_cols, &show),
                binds,
                true,
            )
            .await?;
        if rows.len() as i64 > req.max_child_rows {
            truncated.push(format!(
                "{}: more than {} child rows, first {} shown",
                ct.qualified_name(),
                req.max_child_rows,
                req.max_child_rows
            ));
        }
        let pk_n = ct.primary_key.len();
        let n = rows.len().min(req.max_child_rows as usize);
        for r in rows.iter().take(n) {
            let x = text(r, 0);
            links.push(Linked {
                relation: relation.into(),
                table: ct.qualified_name(),
                via: via.clone(),
                key: (0..pk_n)
                    .filter_map(|i| text(r, i + 1))
                    .collect::<Vec<_>>()
                    .join(","),
                exists: true,
                same_xmin: x.as_deref() == Some(xmin.as_str()),
                xmin: x,
                axis_column: cax.as_ref().map(|a| a.column.clone()),
                axis_value: cax.as_ref().and_then(|_| text(r, pk_n + 1)),
                status: if *implicit {
                    strata_core::Status::Inferred
                } else {
                    strata_core::Status::Observed
                },
            });
        }
        if n > 0 {
            row_child_tables.push(ct.qualified_name());
        }
        let ev = format!(
            "{n}{} row(s) in {} reference this row via {via}",
            if rows.len() > n { "+" } else { "" },
            ct.qualified_name()
        );
        // "None found" rests on absence, which is never an OBSERVED claim.
        let b = if *implicit || n == 0 {
            ClaimBuilder::inferred(
                ClaimKind::RowBiographyEvent,
                subject.clone(),
                Confidence::clamped(0.6),
                "seance",
            )
        } else {
            ClaimBuilder::observed(ClaimKind::RowBiographyEvent, subject.clone(), "seance")
        };
        let b = b.param("row", &row_label).param("event", &ev).param(
            "source",
            if *implicit {
                "implicit link by column name"
            } else {
                "foreign-key lookup"
            },
        );
        let b = if n == 0 {
            b.evidence(Evidence::Absence {
                what: format!("rows in {}", ct.qualified_name()),
                searched: format!("index on {}", cols.join(", ")),
            })
        } else {
            b.evidence(Evidence::Aggregate {
                query_id: "seance.children".into(),
                metric: format!("rows[{}]", ct.qualified_name()),
                value: n as f64,
            })
        };
        if let Ok(c) = b.build() {
            claims.push(c);
        }
        if !*implicit && let [c] = fk_cols.as_slice() {
            checkable_children.push((ct, c));
        }
    }

    // 7. Transaction mates among the rows already fetched.
    let mates: Vec<String> = if mates_ok {
        links
            .iter()
            .filter(|l| l.same_xmin)
            .map(|l| format!("{} {}", l.table, l.key))
            .collect()
    } else {
        Vec::new()
    };
    if !mates_ok {
        limits.push(format!(
            "Transaction mates suppressed: xmin class {:?} ({}).",
            reliability.class, reliability.reason
        ));
    } else if !mates.is_empty()
        && let Ok(c) = ClaimBuilder::inferred(
            ClaimKind::RowBiographyEvent,
            subject.clone(),
            Confidence::clamped(0.7),
            "seance",
        )
        .param("row", &row_label)
        .param(
            "event",
            format!("written by the same transaction as {}", mates.join(", ")),
        )
        .param("source", "xmin comparison")
        .evidence(Evidence::Aggregate {
            query_id: "seance.xmin".into(),
            metric: "shared_xmin_rows".into(),
            value: mates.len() as f64,
        })
        .caveat(LimitCode::XminLastWriter)
        .build()
    {
        claims.push(c);
    }

    // 8. Partial-write suspicion against PK neighbours as peers.
    let mut siblings = Vec::new();
    if neighbour_keys.len() >= logic::MIN_PEERS {
        for (ct, fkc) in &checkable_children {
            let rows = ctx
                .rows(
                    "seance.siblings",
                    sql::children_present(ct, fkc),
                    vec![Bind::TextArray(neighbour_keys.clone())],
                    true,
                )
                .await;
            let rows = match rows {
                Ok(r) => r,
                Err(e) => {
                    not_checked.push(NotChecked {
                        relation: "sibling".into(),
                        table: ct.qualified_name(),
                        via: fkc.name.clone(),
                        reason: format!("peer check refused: {e}"),
                    });
                    continue;
                }
            };
            let with = rows.len();
            let s = logic::sibling_check(
                &ct.qualified_name(),
                row_child_tables.contains(&ct.qualified_name()),
                neighbour_keys.len(),
                with,
            );
            if s.suspicious
                && let Ok(c) = ClaimBuilder::inferred(ClaimKind::RowBiographyEvent, subject.clone(), Confidence::clamped(s.wilson_lower * 0.8), "seance")
                    .param("row", &row_label)
                    .param("event", format!("expected sibling missing: no rows in {} although {}/{} neighbouring rows have some", s.child_table, s.peers_with_child, s.peers))
                    .param("source", "peer comparison")
                    .evidence(Evidence::Aggregate { query_id: "seance.siblings".into(), metric: "peer_rate_wilson_lower".into(), value: s.wilson_lower })
                    .caveat(LimitCode::Sampled)
                    .caveat(LimitCode::NoCauses)
                    .build()
            {
                claims.push(c);
            }
            siblings.push(s);
        }
    }

    // 9. Era membership from a saved era report.
    let mut era_out = Vec::new();
    let my_axis = axis::choose(t, None, None).ok();
    if let (Some(rep), Some(ax)) = (eras, my_axis.as_ref()) {
        if let Some(te) = rep.tables.iter().find(|x| x.table == req.table) {
            let row_axis = values
                .get(&ax.column)
                .cloned()
                .flatten()
                .and_then(|v| axis_us(ax.kind, &v));
            let (specs, _) = strata_eras::columns_for(t, ax);
            for b in &te.boundaries {
                let Some(av) = row_axis else { break };
                let side = logic::side(av, b.lo, b.hi);
                let (mut conv, mut colname, mut note) = ("unknown".to_owned(), None, String::new());
                if let (Some(basis), Some(h)) = (&b.basis, hasher)
                    && let Some(spec) = specs.get(basis.column_index)
                {
                    let v = values.get(&spec.name).cloned().flatten();
                    let s = strata_eras::summary::summarize_column(
                        spec.kind,
                        std::iter::once(v),
                        h,
                        false,
                    );
                    let mut l = strata_eras::features::Labels::default();
                    let cats = strata_eras::features::counts(basis.feature, &s, &mut l);
                    let inb = cats.keys().any(|k| basis.before_only.contains(k));
                    let ina = cats.keys().any(|k| basis.after_only.contains(k));
                    conv = logic::convention(side, inb, ina).to_owned();
                    colname = Some(spec.name.clone());
                    note = format!(
                        "{} of column {}",
                        strata_eras::features::Feature::describe(basis.feature),
                        spec.name
                    );
                }
                if conv.starts_with("violates")
                    && let Ok(c) = ClaimBuilder::inferred(ClaimKind::RowBiographyEvent, subject.clone(), Confidence::clamped(0.6), "seance")
                        .param("row", &row_label)
                        .param("event", format!("is {side} boundary {} but carries a convention seen only on the other side ({note})", b.id))
                        .param("source", "era report")
                        .evidence(row_ref.clone())
                        .caveat(LimitCode::Sampled)
                        .build()
                {
                    claims.push(c);
                }
                era_out.push(EraMembership {
                    table: te.table.clone(),
                    boundary: b.id.clone(),
                    lo_label: b.lo_label.clone(),
                    hi_label: b.hi_label.clone(),
                    side: side.to_owned(),
                    column: colname,
                    convention: conv,
                    note,
                });
            }
        }
    } else if eras.is_none() {
        limits.push("No saved era report for this connection: run a Dig Site scan to see which era this row belongs to.".into());
    }

    // 10. Timeline.
    let mut timeline = Vec::new();
    if let Some(ax) = my_axis.as_ref().filter(|a| a.kind.is_time())
        && let Some(v) = values.get(&ax.column).cloned().flatten()
    {
        timeline.push(TimelineEvent {
            at_us: axis_us(ax.kind, &v),
            at: Some(v),
            label: format!(
                "{} value of this row (the column's meaning is inferred)",
                ax.column
            ),
            status: strata_core::Status::Observed,
            source: req.table.clone(),
        });
    }
    if let Some(ts) = &commit_ts {
        timeline.push(TimelineEvent {
            at_us: parse_pg_timestamp(ts),
            at: Some(ts.clone()),
            label: format!("this tuple version committed (transaction {xmin})"),
            status: strata_core::Status::Observed,
            source: "pg_xact_commit_timestamp".into(),
        });
    }
    for l in &links {
        if let Some(v) = &l.axis_value {
            timeline.push(TimelineEvent {
                at_us: parse_pg_timestamp(v),
                at: Some(v.clone()),
                label: format!(
                    "{} {} {} ({})",
                    l.relation.replace('_', " "),
                    l.table,
                    l.key,
                    l.axis_column.clone().unwrap_or_default()
                ),
                status: l.status,
                source: l.via.clone(),
            });
        }
    }
    for e in &era_out {
        if let Some(te) = eras.and_then(|r| r.tables.iter().find(|x| x.table == e.table))
            && let Some(b) = te.boundaries.iter().find(|b| b.id == e.boundary)
        {
            timeline.push(TimelineEvent {
                at_us: Some(b.lo),
                at: Some(b.lo_label.clone()),
                label: format!(
                    "era boundary {} in {} ({})",
                    b.id,
                    te.table,
                    b.columns.join(", ")
                ),
                status: strata_core::Status::Inferred,
                source: "era report".into(),
            });
        }
    }
    timeline.sort_by_key(|e| e.at_us.unwrap_or(i64::MAX));

    for tr in &truncated {
        limits.push(format!("Truncated: {tr}"));
    }
    Ok(Biography {
        table: req.table.clone(),
        pk: t
            .primary_key
            .iter()
            .cloned()
            .zip(req.pk.iter().cloned())
            .collect(),
        found: true,
        fields,
        xmin: Some(xmin),
        commit_ts,
        commit_ts_note,
        reliability: Some(reliability),
        links,
        not_checked,
        mates,
        siblings,
        eras: era_out,
        timeline,
        claims,
        limits,
        mentions: Vec::new(),
        stats: Stats {
            queries: ctx.queries,
            millis: started.elapsed().as_millis() as u64,
            truncated,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singular_names() {
        assert_eq!(singular("orders"), "order");
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("audit_log"), "audit_log");
        assert_eq!(singular("OrderItems"), "order_item");
        assert_eq!(singular("addresses"), "address");
        assert_eq!(singular("status"), "status");
        assert_eq!(singular("analysis"), "analysis");
        assert!(entity_names("tbl_users").contains(&"user".to_owned()));
        assert!(compatible_types("bigint", "integer"));
        assert!(!compatible_types("uuid", "text"));
    }
}
