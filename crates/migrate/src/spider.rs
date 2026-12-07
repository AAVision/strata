//! The column spider: given one column (the original), find every other
//! place in the database that holds copies of its values, and measure each
//! copy exactly. Read-only throughout.
//!
//! 1. **Original**: one full scan for its size, blanks and how many of its own
//!    values only differ by spaces, case or format (internal variants).
//! 2. **JSON keys**: up to [`JSON_DOCS`] documents per json/jsonb column are
//!    walked in memory to list key paths that hold text.
//! 3. **Sample pass**: the first [`SAMPLE_ROWS`] rows of every candidate
//!    column (text, numbers, UUIDs, JSON text keys) are compared with the
//!    original's values at the loosest level. Batched, so the original is
//!    read once per [`BATCH`] candidates. This pass only decides which
//!    columns get an exact scan; it is never reported as a result.
//! 4. **Exact pass**: every row of each remaining candidate is classified
//!    against all of the original's values ([`Level`]). These are the numbers
//!    the report shows.
//! 5. **Linked rows**: where a copy's table references the original's table
//!    (foreign key) or is the same table, each copy value is compared with the
//!    value of the very row it belongs to: same, written differently, or a
//!    different value (stale).
//!
//! Values are compared in the database; Strata receives counts. Example pairs
//! are fetched only on request, for the screen.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Table};

use crate::rules::{
    Level, sql_copy_laterals, sql_key_case, sql_key_format, sql_key_spaces, sql_target_keys,
};
use crate::{Location, MigrateError, ident, is_json_type};

/// Rows per candidate in the sample pass.
pub const SAMPLE_ROWS: u32 = 2000;
/// Candidates per sample-pass query.
pub const BATCH: usize = 60;
pub const JSON_DOCS: u32 = 200;
const JSON_PATHS_PER_COLUMN: usize = 25;
const MAX_CANDIDATES: usize = 20_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpiderOptions {
    /// Longest a single full scan may run.
    pub timeout_secs: u64,
    #[serde(default = "yes")]
    pub include_json: bool,
}
fn yes() -> bool {
    true
}
impl Default for SpiderOptions {
    fn default() -> Self {
        Self {
            timeout_secs: 600,
            include_json: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriginalProfile {
    pub rows: i64,
    pub nulls: i64,
    pub blanks: i64,
    pub distinct: i64,
    /// Distinct values once spaces are normalised / case ignored / only letters and digits kept.
    pub distinct_spaces: i64,
    pub distinct_case: i64,
    pub distinct_format: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyKind {
    /// Most values are the original's values.
    Copy,
    /// A good share are.
    Partial,
    /// Few are; probably a different kind of data that overlaps by chance.
    Weak,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkedCompare {
    /// How the copy's row reaches the original's row.
    pub via: String,
    /// Foreign-key column in the copy's table (None for the same table).
    pub fk_column: Option<String>,
    /// `same`, `spaces`, `case`, `format`, `different`, `original_empty`, `copy_empty`.
    pub counts: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyReport {
    pub location: Location,
    pub row_estimate: f64,
    pub kind: CopyKind,
    /// Rows per [`Level`] name.
    pub counts: BTreeMap<String, i64>,
    /// Distinct letters-and-digits keys per level (how many different values).
    pub distinct: BTreeMap<String, i64>,
    pub sample_hits: u64,
    pub linked: Option<LinkedCompare>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

impl CopyReport {
    pub fn count(&self, l: Level) -> i64 {
        self.counts.get(l.as_str()).copied().unwrap_or(0)
    }
    pub fn non_blank(&self) -> i64 {
        Level::ALL
            .iter()
            .filter(|l| !matches!(l, Level::Empty | Level::Null))
            .map(|l| self.count(*l))
            .sum()
    }
    pub fn matched(&self) -> i64 {
        Level::ALL
            .iter()
            .filter(|l| l.matched())
            .map(|l| self.count(*l))
            .sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpiderReport {
    pub original: Location,
    pub database: String,
    pub started_at: String,
    pub profile: Option<OriginalProfile>,
    pub copies: Vec<CopyReport>,
    pub candidates: usize,
    pub tables: usize,
    pub exact_scans: usize,
    pub notes: Vec<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpiderEvent {
    /// `original`, `json`, `sample`, `exact`, `linked`, `done`.
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
    pub what: String,
    pub found: usize,
}

/// Column types a copy can live in (compared as text).
pub fn is_candidate_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    if t.ends_with("[]") {
        return false;
    }
    let base = t.split('(').next().unwrap_or("").trim();
    matches!(
        base,
        "text"
            | "citext"
            | "character varying"
            | "character"
            | "varchar"
            | "smallint"
            | "integer"
            | "bigint"
            | "numeric"
            | "uuid"
    )
}

fn scannable(t: &Table) -> bool {
    (t.kind == "r" || t.kind == "p") && !t.is_partition
}

fn find_table<'a>(snap: &'a CatalogSnapshot, l: &Location) -> Option<&'a Table> {
    snap.tables
        .iter()
        .find(|t| t.schema == l.schema && t.name == l.table)
}

/// Plain candidate columns (JSON key paths are added after the JSON pass).
pub fn plain_candidates(snap: &CatalogSnapshot, original: &Location) -> Vec<Location> {
    let mut out = Vec::new();
    for t in snap.tables.iter().filter(|t| scannable(t)) {
        for c in &t.columns {
            if !is_candidate_type(&c.data_type) {
                continue;
            }
            let l = Location {
                schema: t.schema.clone(),
                table: t.name.clone(),
                column: c.name.clone(),
                json_path: Vec::new(),
                data_type: c.data_type.clone(),
            };
            if l.id() != original.id() {
                out.push(l);
            }
        }
    }
    out
}

/// Text-holding key paths in sampled JSON documents, most common first.
pub fn json_text_paths(docs: &[String]) -> Vec<(Vec<String>, u64)> {
    fn walk(v: &serde_json::Value, p: &mut Vec<String>, out: &mut BTreeMap<Vec<String>, u64>) {
        if p.len() > 6 {
            return;
        }
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    p.push(k.clone());
                    walk(x, p, out);
                    p.pop();
                }
            }
            serde_json::Value::String(_) | serde_json::Value::Number(_) if !p.is_empty() => {
                *out.entry(p.clone()).or_default() += 1;
            }
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    for d in docs {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(d) {
            walk(&v, &mut Vec::new(), &mut out);
        }
    }
    let mut v: Vec<_> = out.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(JSON_PATHS_PER_COLUMN);
    v
}

// ------------------------------------------------------------- queries ----

pub fn profile_sql(o: &Location) -> String {
    format!(
        "SELECT count(*)::bigint, count(r.x)::bigint, count(*) FILTER (WHERE r.x IS NOT NULL AND k.s = '')::bigint, \
         count(DISTINCT r.x)::bigint, count(DISTINCT k.s)::bigint, count(DISTINCT k.c)::bigint, \
         count(DISTINCT k.f) FILTER (WHERE k.f <> '')::bigint \
         FROM {} AS src CROSS JOIN LATERAL (SELECT ({})::text COLLATE \"C\" AS x) AS r \
         CROSS JOIN LATERAL (SELECT {} AS s, {} AS c, {} AS f) AS k",
        o.table_sql(),
        o.expr("src"),
        sql_key_spaces("r.x"),
        sql_key_case("r.x"),
        sql_key_format("r.x"),
    )
}

fn json_docs_sql(t: &Table, col: &str) -> String {
    format!(
        "SELECT s.v::text FROM (SELECT {c} AS v FROM {}.{} WHERE {c} IS NOT NULL LIMIT {JSON_DOCS}) AS s",
        ident(&t.schema),
        ident(&t.name),
        c = ident(col)
    )
}

/// The sample pass for a batch of candidates: per candidate, sampled
/// non-blank values and how many of them match the original at any level.
pub fn sample_sql(original: &Location, batch: &[Location]) -> String {
    let parts: Vec<String> = batch
        .iter()
        .enumerate()
        .map(|(i, l)| {
            format!(
                "SELECT {i} AS i, {} AS f FROM (SELECT ({})::text COLLATE \"C\" AS x FROM {} AS src LIMIT {SAMPLE_ROWS}) AS s{i}",
                sql_key_format(&format!("s{i}.x")),
                l.expr("src"),
                l.table_sql()
            )
        })
        .collect();
    format!(
        "WITH tf AS MATERIALIZED (SELECT DISTINCT {} AS f FROM {} AS t), s AS ({}) \
         SELECT s.i, count(*) FILTER (WHERE s.f <> '')::bigint, \
         count(*) FILTER (WHERE s.f <> '' AND s.f IN (SELECT f FROM tf))::bigint FROM s GROUP BY s.i",
        sql_key_format(&format!("({})::text COLLATE \"C\"", original.expr("t"))),
        original.table_sql(),
        parts.join(" UNION ALL ")
    )
}

/// The exact pass for one copy: rows and distinct keys per level.
pub fn exact_sql(original: &Location, copy: &Location) -> String {
    format!(
        "WITH {} SELECT k.lvl, count(*)::bigint, count(DISTINCT k.f)::bigint FROM {} AS src{} GROUP BY k.lvl",
        sql_target_keys(&original.table_sql(), &original.expr("t")),
        copy.table_sql(),
        sql_copy_laterals(&copy.expr("src"))
    )
}

/// Keys of one value: `{r}.x` and `{k}.s`, `{k}.c`, `{k}.f`.
fn keys_laterals(expr: &str, r: &str, k: &str) -> String {
    format!(
        " CROSS JOIN LATERAL (SELECT ({expr})::text COLLATE \"C\" AS x) AS {r} \
         CROSS JOIN LATERAL (SELECT {s} AS s, {c} AS c, {f} AS f) AS {k}",
        s = sql_key_spaces(&format!("{r}.x")),
        c = sql_key_case(&format!("{r}.x")),
        f = sql_key_format(&format!("{r}.x")),
    )
}

/// How the copy's row reaches the original's row: a foreign key from the
/// copy's table to the original's single-column primary key, or the same row.
pub fn link_path(
    snap: &CatalogSnapshot,
    original: &Location,
    copy: &Location,
) -> Option<(String, Option<String>)> {
    if copy.same_table(original) {
        return Some(("the same row".into(), None));
    }
    let ot = find_table(snap, original)?;
    let ct = find_table(snap, copy)?;
    let [pk] = ot.primary_key.as_slice() else {
        return None;
    };
    ct.foreign_keys
        .iter()
        .find(|f| {
            f.ref_schema == ot.schema
                && f.ref_table == ot.name
                && f.columns.len() == 1
                && f.ref_columns.as_slice() == [pk.clone()]
        })
        .and_then(|f| {
            f.columns.first().map(|c| {
                (
                    format!("{}.{c} → {}.{pk}", copy.table, original.table),
                    Some(c.clone()),
                )
            })
        })
}

const LINKED_CASE: &str = "CASE WHEN r.x IS NULL OR k.s = '' THEN 'copy_empty' WHEN tr.x IS NULL OR tk2.s = '' THEN 'original_empty' \
     WHEN r.x = tr.x THEN 'same' WHEN k.s = tk2.s THEN 'spaces' WHEN k.c = tk2.c THEN 'case' \
     WHEN k.f <> '' AND k.f = tk2.f THEN 'format' ELSE 'different' END";

/// FROM clause (with key laterals `r`/`k` for the copy, `tr`/`tk2` for the
/// original of the same row) shared by the linked count and its samples.
fn linked_from(snap: &CatalogSnapshot, original: &Location, copy: &Location) -> Option<String> {
    let (_, fk) = link_path(snap, original, copy)?;
    let (from, oexpr) = match &fk {
        None => (format!("{} AS src", copy.table_sql()), original.expr("src")),
        Some(fk) => {
            let ot = find_table(snap, original)?;
            (
                format!(
                    "{} AS src JOIN {} AS t ON t.{} = src.{}",
                    copy.table_sql(),
                    original.table_sql(),
                    ident(ot.primary_key.first()?),
                    ident(fk)
                ),
                original.expr("t"),
            )
        }
    };
    Some(format!(
        "{from}{}{}",
        keys_laterals(&copy.expr("src"), "r", "k"),
        keys_laterals(&oexpr, "tr", "tk2"),
    ))
}

/// Row-by-row comparison of a copy with the original value of its own row.
pub fn linked_sql(snap: &CatalogSnapshot, original: &Location, copy: &Location) -> Option<String> {
    Some(format!(
        "SELECT {LINKED_CASE} AS lvl, count(*)::bigint FROM {} GROUP BY 1",
        linked_from(snap, original, copy)?
    ))
}

/// Example pairs for one level of one copy: the copy's value and the
/// original value it matches (none for `missing`).
pub fn samples_sql(original: &Location, copy: &Location, level: Level) -> String {
    let key = match level {
        Level::Spaces => Some(("s", "k.s")),
        Level::Case => Some(("c", "k.c")),
        Level::Format => Some(("f", "k.f")),
        Level::Exact => Some(("v", "r.x")),
        _ => None,
    };
    let orig = key.map_or("NULL::text".to_owned(), |(col, k)| {
        format!("(SELECT min(tk.v) FROM tk WHERE tk.{col} = {k})")
    });
    format!(
        "WITH {} SELECT r.x, {orig} FROM {} AS src{} WHERE k.lvl = $1 LIMIT 8",
        sql_target_keys(&original.table_sql(), &original.expr("t")),
        copy.table_sql(),
        sql_copy_laterals(&copy.expr("src"))
    )
}

/// Example pairs of a linked comparison category.
pub fn linked_samples_sql(
    snap: &CatalogSnapshot,
    original: &Location,
    copy: &Location,
) -> Option<String> {
    Some(format!(
        "SELECT r.x, tr.x FROM {} WHERE ({LINKED_CASE}) = $1 LIMIT 8",
        linked_from(snap, original, copy)?
    ))
}

// ------------------------------------------------------------- running ----

async fn rows(
    pool: &ReadOnlyPool,
    timeout: Duration,
    id: &'static str,
    sql: String,
    binds: Vec<Bind>,
) -> Result<Vec<strata_pg_connector::PgRow>, MigrateError> {
    let mut q = GuardedQuery::new(id, sql)?;
    for b in binds {
        q = q.bind(b);
    }
    let mut tx = pool.begin_long(timeout).await?;
    let r = tx.fetch_all(&q).await?;
    tx.finish().await?;
    Ok(r)
}

fn by_level(rs: &[strata_pg_connector::PgRow]) -> (BTreeMap<String, i64>, BTreeMap<String, i64>) {
    let mut counts = BTreeMap::new();
    let mut distinct = BTreeMap::new();
    for r in rs {
        let Ok(l) = r.try_get::<String, _>(0) else {
            continue;
        };
        counts.insert(l.clone(), r.try_get::<i64, _>(1).unwrap_or(0));
        if let Ok(d) = r.try_get::<i64, _>(2) {
            distinct.insert(l, d);
        }
    }
    (counts, distinct)
}

fn kind(matched: i64, non_blank: i64) -> CopyKind {
    let share = if non_blank > 0 {
        matched as f64 / non_blank as f64
    } else {
        0.0
    };
    if share >= 0.5 {
        CopyKind::Copy
    } else if share >= 0.1 {
        CopyKind::Partial
    } else {
        CopyKind::Weak
    }
}

/// Run the spider. `on_event` reports progress; `cancel` stops between queries.
pub async fn run(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    original: &Location,
    opts: &SpiderOptions,
    started_at: String,
    cancel: Option<&AtomicBool>,
    on_event: &(dyn Fn(SpiderEvent) + Send + Sync),
) -> Result<SpiderReport, MigrateError> {
    let t0 = Instant::now();
    let timeout = Duration::from_secs(opts.timeout_secs.max(1));
    let stop = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let ev = |phase: &'static str, done: usize, total: usize, what: String, found: usize| {
        on_event(SpiderEvent {
            phase,
            done,
            total,
            what,
            found,
        });
    };
    let ot = find_table(snap, original)
        .ok_or_else(|| MigrateError::Invalid(format!("{} not found", original.id())))?;
    if original.is_json() || !ot.columns.iter().any(|c| c.name == original.column) {
        return Err(MigrateError::Invalid(
            "choose a plain column of a table".into(),
        ));
    }
    let mut notes = Vec::new();

    // 1. The original.
    ev("original", 0, 1, original.id(), 0);
    let profile = match rows(
        pool,
        timeout,
        "spider.original",
        profile_sql(original),
        vec![],
    )
    .await
    {
        Ok(r) => r.first().map(|r| {
            let g = |i| r.try_get::<i64, _>(i).unwrap_or(0);
            OriginalProfile {
                rows: g(0),
                nulls: g(0) - g(1),
                blanks: g(2),
                distinct: g(3),
                distinct_spaces: g(4),
                distinct_case: g(5),
                distinct_format: g(6),
            }
        }),
        Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
        Err(e) => return Err(e),
    };

    // 2. JSON key paths.
    let mut cands = plain_candidates(snap, original);
    if opts.include_json {
        let json_cols: Vec<(&Table, &strata_profiler::schema::Column)> = snap
            .tables
            .iter()
            .filter(|t| scannable(t))
            .flat_map(|t| {
                t.columns
                    .iter()
                    .filter(|c| is_json_type(&c.data_type))
                    .map(move |c| (t, c))
            })
            .collect();
        for (i, (t, c)) in json_cols.iter().enumerate() {
            if stop() {
                return Err(MigrateError::Cancelled);
            }
            ev(
                "json",
                i,
                json_cols.len(),
                format!("{}.{}.{}", t.schema, t.name, c.name),
                0,
            );
            match rows(
                pool,
                timeout,
                "spider.json",
                json_docs_sql(t, &c.name),
                vec![],
            )
            .await
            {
                Ok(rs) => {
                    let docs: Vec<String> = rs
                        .iter()
                        .filter_map(|r| r.try_get::<String, _>(0).ok())
                        .collect();
                    for (p, _) in json_text_paths(&docs) {
                        cands.push(Location {
                            schema: t.schema.clone(),
                            table: t.name.clone(),
                            column: c.name.clone(),
                            json_path: p,
                            data_type: c.data_type.clone(),
                        });
                    }
                }
                Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                Err(e) => notes.push(format!(
                    "{}.{}.{}: JSON not read ({e})",
                    t.schema, t.name, c.name
                )),
            }
        }
    }
    if cands.len() > MAX_CANDIDATES {
        notes.push(format!(
            "{} candidate columns; only the first {MAX_CANDIDATES} were checked.",
            cands.len()
        ));
        cands.truncate(MAX_CANDIDATES);
    }
    let tables = cands
        .iter()
        .map(|l| (l.schema.clone(), l.table.clone()))
        .collect::<std::collections::BTreeSet<_>>()
        .len();

    // 3. Sample pass.
    let mut hits: Vec<(Location, u64)> = Vec::new();
    let batches: Vec<&[Location]> = cands.chunks(BATCH).collect();
    for (bi, batch) in batches.iter().enumerate() {
        if stop() {
            return Err(MigrateError::Cancelled);
        }
        ev(
            "sample",
            bi * BATCH,
            cands.len(),
            batch
                .first()
                .map(|l| format!("{}.{}", l.schema, l.table))
                .unwrap_or_default(),
            hits.len(),
        );
        match rows(
            pool,
            timeout,
            "spider.sample",
            sample_sql(original, batch),
            vec![],
        )
        .await
        {
            Ok(rs) => {
                for r in rs {
                    let i = r.try_get::<i32, _>(0).unwrap_or(-1);
                    let n = r.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64;
                    let m = r.try_get::<i64, _>(2).unwrap_or(0).max(0) as u64;
                    if let Some(l) = usize::try_from(i).ok().and_then(|i| batch.get(i))
                        && (m >= 3 || (m >= 1 && n <= 5))
                    {
                        hits.push((l.clone(), m));
                    }
                }
            }
            Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
            Err(_) => {
                // One unreadable table should not hide the rest: retry one by one.
                for l in batch.iter() {
                    match rows(
                        pool,
                        timeout,
                        "spider.sample",
                        sample_sql(original, std::slice::from_ref(l)),
                        vec![],
                    )
                    .await
                    {
                        Ok(rs) => {
                            if let Some(r) = rs.first() {
                                let n = r.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64;
                                let m = r.try_get::<i64, _>(2).unwrap_or(0).max(0) as u64;
                                if m >= 3 || (m >= 1 && n <= 5) {
                                    hits.push((l.clone(), m));
                                }
                            }
                        }
                        Err(e) => notes.push(format!("{}: not readable ({e})", l.id())),
                    }
                }
            }
        }
    }

    // 4. Exact pass and 5. linked comparison.
    let mut copies = Vec::new();
    let total = hits.len();
    for (i, (l, sample_hits)) in hits.into_iter().enumerate() {
        if stop() {
            return Err(MigrateError::Cancelled);
        }
        ev("exact", i, total, l.id(), copies.len());
        let started = Instant::now();
        let row_estimate = find_table(snap, &l).map_or(-1.0, |t| t.row_estimate);
        match rows(
            pool,
            timeout,
            "spider.exact",
            exact_sql(original, &l),
            vec![],
        )
        .await
        {
            Ok(rs) => {
                let (counts, distinct) = by_level(&rs);
                let mut c = CopyReport {
                    location: l.clone(),
                    row_estimate,
                    kind: CopyKind::Weak,
                    counts,
                    distinct,
                    sample_hits,
                    linked: None,
                    elapsed_ms: 0,
                    error: None,
                };
                c.kind = kind(c.matched(), c.non_blank());
                if c.kind != CopyKind::Weak
                    && let (Some(sql), Some((via, fk))) = (
                        linked_sql(snap, original, &l),
                        link_path(snap, original, &l),
                    )
                {
                    ev("linked", i, total, l.id(), copies.len());
                    match rows(pool, timeout, "spider.linked", sql, vec![]).await {
                        Ok(rs) => {
                            c.linked = Some(LinkedCompare {
                                via,
                                fk_column: fk,
                                counts: by_level(&rs).0,
                            });
                        }
                        Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                        Err(e) => notes.push(format!("{}: linked rows not compared ({e})", l.id())),
                    }
                }
                c.elapsed_ms = started.elapsed().as_millis() as u64;
                copies.push(c);
            }
            Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
            Err(e) => copies.push(CopyReport {
                location: l.clone(),
                row_estimate,
                kind: CopyKind::Partial,
                counts: BTreeMap::new(),
                distinct: BTreeMap::new(),
                sample_hits,
                linked: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(format!("not counted: {e}")),
            }),
        }
    }
    copies.sort_by(|a, b| {
        let rank = |k: CopyKind| match k {
            CopyKind::Copy => 0,
            CopyKind::Partial => 1,
            CopyKind::Weak => 2,
        };
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then(b.matched().cmp(&a.matched()))
            .then(a.location.id().cmp(&b.location.id()))
    });
    let exact_scans = copies.len();
    ev(
        "done",
        total,
        total,
        String::new(),
        copies.iter().filter(|c| c.kind != CopyKind::Weak).count(),
    );
    Ok(SpiderReport {
        original: original.clone(),
        database: snap.database.clone(),
        started_at,
        profile,
        copies,
        candidates: cands.len(),
        tables,
        exact_scans,
        notes,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

/// Example pairs (copy value, original value) for one level, for the screen.
pub async fn samples(
    pool: &ReadOnlyPool,
    original: &Location,
    copy: &Location,
    level: Level,
    timeout: Duration,
) -> Result<Vec<(String, Option<String>)>, MigrateError> {
    let rs = rows(
        pool,
        timeout,
        "spider.samples",
        samples_sql(original, copy, level),
        vec![Bind::Text(level.as_str().into())],
    )
    .await?;
    Ok(rs
        .iter()
        .map(|r| {
            (
                r.try_get::<Option<String>, _>(0)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                r.try_get::<Option<String>, _>(1).ok().flatten(),
            )
        })
        .collect())
}

/// Example pairs (copy value, its own row's original value) for a linked category.
pub async fn linked_samples(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    original: &Location,
    copy: &Location,
    category: &str,
    timeout: Duration,
) -> Result<Vec<(String, Option<String>)>, MigrateError> {
    let sql = linked_samples_sql(snap, original, copy)
        .ok_or_else(|| MigrateError::Invalid("not linked to the original".into()))?;
    let rs = rows(
        pool,
        timeout,
        "spider.linked_samples",
        sql,
        vec![Bind::Text(category.into())],
    )
    .await?;
    Ok(rs
        .iter()
        .map(|r| {
            (
                r.try_get::<Option<String>, _>(0)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                r.try_get::<Option<String>, _>(1).ok().flatten(),
            )
        })
        .collect())
}
