//! Migration plan for any column: make every copy agree with the original.
//!
//! Actions per copy:
//! - **Align**: where the copy holds one of the original's values written
//!   differently (spaces, case, format), replace it with the original's exact
//!   spelling. Only when exactly one original value fits.
//! - **Sync**: the copy's row is linked to an original row (foreign key or the
//!   same row): set the copy to that row's original value wherever it differs,
//!   which also fixes stale copies.
//! - **Link**: add a column pointing at the original row with the same value.
//!
//! Optional first step: clean the original itself (invisible characters and
//! extra spaces only).
//!
//! As in [`crate::plan`], each step is one `SELECT` that the preview counts
//! and the script copies into a backup table, checks, applies and checks
//! again. Every step matches through keys that the earlier steps cannot
//! change (cleaning only removes what the keys already ignore), so the
//! preview counts stay exact for the whole script.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use strata_pg_connector::{GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Table};

use crate::plan::{Review, Scripts};
use crate::rules::{Level, sql_key_case, sql_key_format, sql_key_spaces};
use crate::spider::link_path;
use crate::{Location, MigrateError, ident};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyAction {
    Align,
    Sync,
    Link,
    Ignore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyInput {
    pub location: Location,
    pub action: CopyAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenericInput {
    pub original: Location,
    pub copies: Vec<CopyInput>,
    /// Differences Align may fix (any of `spaces`, `case`, `format`).
    pub align_levels: Vec<Level>,
    /// Clean invisible characters and extra spaces in the original first.
    #[serde(default)]
    pub clean_original: bool,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}
fn default_timeout() -> u64 {
    600
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resolved {
    pub pk: BTreeMap<String, Vec<String>>,
    pub col_type: BTreeMap<String, String>,
    pub original_pk_type: Option<String>,
    /// Location id → FK column (Sync through a foreign key); absent for same-row sync.
    pub sync_fk: BTreeMap<String, Option<String>>,
    pub link_column: BTreeMap<String, String>,
    /// The original column has a single-column unique index.
    pub original_unique: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GStepKind {
    CleanOriginal,
    Align,
    Sync,
    Link,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GStep {
    pub n: usize,
    pub kind: GStepKind,
    pub location: String,
    pub title: String,
    pub expected: Option<i64>,
    pub why_unknown: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenericPlan {
    pub id: String,
    pub database: String,
    pub created_at: String,
    pub input: GenericInput,
    pub resolved: Resolved,
    pub steps: Vec<GStep>,
    pub reviews: Vec<Review>,
    pub warnings: Vec<String>,
}

fn find_table<'a>(snap: &'a CatalogSnapshot, l: &Location) -> Option<&'a Table> {
    snap.tables
        .iter()
        .find(|t| t.schema == l.schema && t.name == l.table)
}

fn safe_type(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 64
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ','))
}

fn friendly(l: &Location) -> String {
    crate::plan::friendly(l)
}

/// The action Strata suggests for a copy, from the schema alone.
pub fn suggest(
    snap: &CatalogSnapshot,
    original: &Location,
    copy: &Location,
) -> (CopyAction, String) {
    suggest_with(snap, original, copy, None)
}

/// Rows that disagree with their own row beyond this share mean the copy is
/// probably a different field (a backup or previous address): never suggest
/// overwriting it from its row.
pub const SYNC_MAX_DIFFERENT: f64 = 0.2;

/// The action Strata suggests, using the spider's own-row comparison when known.
pub fn suggest_with(
    snap: &CatalogSnapshot,
    original: &Location,
    copy: &Location,
    linked: Option<&crate::spider::LinkedCompare>,
) -> (CopyAction, String) {
    let has_pk = find_table(snap, copy).is_some_and(|t| !t.primary_key.is_empty());
    if !copy.is_json() && has_pk {
        if let Some((via, _)) = link_path(snap, original, copy) {
            if let Some(l) = linked {
                let g = |k: &str| l.counts.get(k).copied().unwrap_or(0);
                let agree = g("same") + g("spaces") + g("case") + g("format");
                let differ = g("different");
                if agree + differ > 0
                    && differ as f64 > SYNC_MAX_DIFFERENT * (agree + differ) as f64
                {
                    return (
                        CopyAction::Align,
                        format!(
                            "{}% of its rows hold a different value than their own {} row, so it may be a different field (like a backup or old address): only fix spellings",
                            (differ * 100) / (agree + differ),
                            original.table
                        ),
                    );
                }
            }
            return (
                CopyAction::Sync,
                format!(
                    "linked to the original through {via}: copy the original value of each row"
                ),
            );
        }
        return (
            CopyAction::Align,
            "replace values written differently with the original's spelling".into(),
        );
    }
    let opk = find_table(snap, original).map_or(0, |t| t.primary_key.len());
    if opk == 1 && !copy.same_table(original) {
        (
            CopyAction::Link,
            "cannot be changed in place: link each row to the original row with the same value"
                .into(),
        )
    } else {
        (
            CopyAction::Ignore,
            "cannot be changed in place or linked".into(),
        )
    }
}

pub fn resolve(snap: &CatalogSnapshot, input: &GenericInput) -> Result<Resolved, MigrateError> {
    let bad = |m: String| Err(MigrateError::Invalid(m));
    let o = &input.original;
    let Some(ot) = find_table(snap, o) else {
        return bad(format!("{} not found", o.id()));
    };
    if o.is_json() || !ot.columns.iter().any(|c| c.name == o.column) {
        return bad("the original must be a plain column".into());
    }
    let original_pk_type = match ot.primary_key.as_slice() {
        [p] => ot
            .columns
            .iter()
            .find(|c| &c.name == p)
            .map(|c| c.data_type.clone())
            .filter(|t| safe_type(t)),
        _ => None,
    };
    let mut r = Resolved {
        pk: BTreeMap::new(),
        col_type: BTreeMap::new(),
        original_pk_type,
        sync_fk: BTreeMap::new(),
        link_column: BTreeMap::new(),
        original_unique: ot.indexes.iter().any(|i| {
            i.unique && i.valid && !i.partial && i.key_columns.as_slice() == [o.column.clone()]
        }),
    };
    r.pk.insert(o.id(), ot.primary_key.clone());
    if input.clean_original && ot.primary_key.is_empty() {
        return bad(format!(
            "{} has no primary key, so cleaning it could not be undone",
            friendly(o)
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for c in &input.copies {
        let l = &c.location;
        if l.id() == o.id() || !seen.insert(l.id()) {
            return bad(format!("{} is listed twice", friendly(l)));
        }
        let Some(t) = find_table(snap, l) else {
            return bad(format!("{} not found", l.id()));
        };
        r.pk.insert(l.id(), t.primary_key.clone());
        if let Some(col) = t.columns.iter().find(|x| x.name == l.column) {
            r.col_type.insert(l.id(), col.data_type.clone());
        }
        let in_place = |what: &str| -> Result<(), MigrateError> {
            if l.is_json() {
                return Err(MigrateError::Invalid(format!(
                    "{}: values inside JSON cannot be {what} in place; use Link",
                    friendly(l)
                )));
            }
            if t.primary_key.is_empty() {
                return Err(MigrateError::Invalid(format!(
                    "{}: its table has no primary key, so changes could not be undone",
                    friendly(l)
                )));
            }
            if !r.col_type.get(&l.id()).is_some_and(|ty| safe_type(ty)) {
                return Err(MigrateError::Invalid(format!(
                    "{}: unusual column type",
                    friendly(l)
                )));
            }
            Ok(())
        };
        match c.action {
            CopyAction::Ignore => {}
            CopyAction::Align => {
                in_place("aligned")?;
                if input.align_levels.is_empty() {
                    return bad("choose at least one kind of difference to fix".into());
                }
            }
            CopyAction::Sync => {
                in_place("synced")?;
                match link_path(snap, o, l) {
                    Some((_, fk)) => {
                        r.sync_fk.insert(l.id(), fk);
                    }
                    None => {
                        return bad(format!(
                            "{}: not linked to {} by a foreign key, so there is no row to sync from",
                            friendly(l),
                            o.table
                        ));
                    }
                }
            }
            CopyAction::Link => {
                if l.same_table(o) {
                    return bad(format!(
                        "{}: is in the original's table; use Sync",
                        friendly(l)
                    ));
                }
                if r.original_pk_type.is_none() {
                    return bad(format!(
                        "linking needs a single-column primary key on {}",
                        o.table
                    ));
                }
                let base = format!(
                    "{}_{}",
                    crate::plan::singular_pub(&o.table),
                    ot.primary_key[0]
                );
                let taken = |n: &str| {
                    t.columns.iter().any(|x| x.name == n)
                        || r.link_column.iter().any(|(id, x)| {
                            x == n && id.starts_with(&format!("{}.{}.", l.schema, l.table))
                        })
                };
                let mut name = format!("{base}_link");
                let mut k = 2;
                while taken(&name) {
                    name = format!("{base}_link_{k}");
                    k += 1;
                }
                r.link_column.insert(l.id(), name);
            }
        }
    }
    Ok(r)
}

// ------------------------------------------------------------- selects ----

fn keys(expr: &str, r: &str, k: &str) -> String {
    format!(
        " CROSS JOIN LATERAL (SELECT ({expr})::text COLLATE \"C\" AS x) AS {r} \
         CROSS JOIN LATERAL (SELECT {s} AS s, {c} AS c, {f} AS f) AS {k}",
        s = sql_key_spaces(&format!("{r}.x")),
        c = sql_key_case(&format!("{r}.x")),
        f = sql_key_format(&format!("{r}.x")),
    )
}

/// The original's value after this plan (cleaned when asked).
fn canon(input: &GenericInput, x: &str) -> String {
    if input.clean_original {
        sql_key_spaces(x)
    } else {
        x.to_owned()
    }
}

fn pk_select(pk: &[String]) -> String {
    pk.iter()
        .map(|c| format!("src.{} AS {}", ident(c), ident(c)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Key → the one canonical original value with that key, per allowed level.
fn maps(input: &GenericInput) -> String {
    let o = &input.original;
    let mut out = vec![format!(
        "oc AS MATERIALIZED (SELECT DISTINCT {} AS canon, k.s, k.c, k.f FROM {} AS t{} WHERE t.{} IS NOT NULL AND k.s <> '')",
        canon(input, "r.x"),
        o.table_sql(),
        keys(&o.expr("t"), "r", "k"),
        ident(&o.column)
    )];
    for (lvl, col, name) in [
        (Level::Spaces, "s", "ms"),
        (Level::Case, "c", "mc"),
        (Level::Format, "f", "mf"),
    ] {
        if input.align_levels.contains(&lvl) {
            out.push(format!(
                "{name} AS (SELECT {col} AS key, min(canon) AS canon FROM oc WHERE {col} <> '' GROUP BY {col} HAVING count(DISTINCT canon) = 1)"
            ));
        }
    }
    out.join(", ")
}

fn map_joins(input: &GenericInput) -> (String, String) {
    let mut joins = String::new();
    let mut picks = Vec::new();
    for (lvl, col, name) in [
        (Level::Spaces, "s", "ms"),
        (Level::Case, "c", "mc"),
        (Level::Format, "f", "mf"),
    ] {
        if input.align_levels.contains(&lvl) {
            let _ = write!(
                joins,
                " LEFT JOIN {name} ON {name}.key = k.{col} AND k.{col} <> ''"
            );
            picks.push(format!("{name}.canon"));
        }
    }
    let pick = if picks.len() == 1 {
        picks.remove(0)
    } else {
        format!("COALESCE({})", picks.join(", "))
    };
    (joins, pick)
}

fn align_select(input: &GenericInput, l: &Location, pk: &[String]) -> String {
    let (joins, pick) = map_joins(input);
    format!(
        "WITH {} SELECT {}, r.x AS old_value, {pick} AS new_value FROM {} AS src{}{joins} \
         WHERE {pick} IS NOT NULL AND r.x IS DISTINCT FROM {pick}",
        maps(input),
        pk_select(pk),
        l.table_sql(),
        keys(&l.expr("src"), "r", "k"),
    )
}

fn sync_from(input: &GenericInput, r: &Resolved, l: &Location) -> Option<String> {
    let o = &input.original;
    let fk = r.sync_fk.get(&l.id())?;
    let (from, oexpr) = match fk {
        None => (format!("{} AS src", l.table_sql()), o.expr("src")),
        Some(fk) => (
            format!(
                "{} AS src JOIN {} AS t ON t.{} = src.{}",
                l.table_sql(),
                o.table_sql(),
                ident(r.pk.get(&o.id())?.first()?),
                ident(fk)
            ),
            o.expr("t"),
        ),
    };
    Some(format!(
        "{from}{}{}",
        keys(&l.expr("src"), "r", "k"),
        keys(&oexpr, "tr", "tk2")
    ))
}

fn sync_select(input: &GenericInput, r: &Resolved, l: &Location, pk: &[String]) -> Option<String> {
    let c = canon(input, "tr.x");
    Some(format!(
        "SELECT {}, r.x AS old_value, {c} AS new_value FROM {} WHERE tr.x IS NOT NULL AND tk2.s <> '' AND r.x IS DISTINCT FROM {c}",
        pk_select(pk),
        sync_from(input, r, l)?
    ))
}

fn link_maps(input: &GenericInput, pk: &str) -> String {
    let o = &input.original;
    let base = format!(
        "ok AS MATERIALIZED (SELECT t.{}::text AS pk, k.s, k.c, k.f FROM {} AS t{} WHERE k.s <> '')",
        ident(pk),
        o.table_sql(),
        keys(&o.expr("t"), "r", "k")
    );
    let per = |col: &str, name: &str| {
        format!(
            "{name} AS (SELECT {col} AS key, min(pk) AS pk FROM ok WHERE {col} <> '' GROUP BY {col} HAVING count(*) = 1)"
        )
    };
    format!(
        "{base}, {}, {}, {}",
        per("s", "ps"),
        per("c", "pc"),
        per("f", "pf")
    )
}

fn link_select(input: &GenericInput, l: &Location, opk: &str) -> String {
    format!(
        "WITH {} SELECT src.tableoid AS toid, src.ctid AS rid, COALESCE(ps.pk, pc.pk, pf.pk) AS pk FROM {} AS src{} \
         LEFT JOIN ps ON ps.key = k.s AND k.s <> '' LEFT JOIN pc ON pc.key = k.c AND k.c <> '' LEFT JOIN pf ON pf.key = k.f AND k.f <> '' \
         WHERE COALESCE(ps.pk, pc.pk, pf.pk) IS NOT NULL",
        link_maps(input, opk),
        l.table_sql(),
        keys(&l.expr("src"), "r", "k"),
    )
}

fn clean_select(input: &GenericInput, r: &Resolved) -> Option<String> {
    let o = &input.original;
    let pk = r.pk.get(&o.id())?;
    let (with, cond) = if r.original_unique {
        (
            format!(
                "WITH dup AS (SELECT k.s FROM {} AS src{} WHERE k.s <> '' GROUP BY k.s HAVING count(*) > 1) ",
                o.table_sql(),
                keys(&o.expr("src"), "r", "k")
            ),
            " AND NOT EXISTS (SELECT 1 FROM dup WHERE dup.s = k.s)",
        )
    } else {
        (String::new(), "")
    };
    Some(format!(
        "{with}SELECT {}, r.x AS old_value, k.s AS new_value FROM {} AS src{} WHERE k.s <> '' AND r.x <> k.s{cond}",
        pk_select(pk),
        o.table_sql(),
        keys(&o.expr("src"), "r", "k"),
    ))
}

pub fn steps(input: &GenericInput, r: &Resolved) -> Vec<GStep> {
    let mut out: Vec<GStep> = Vec::new();
    let mut push = |kind, location: String, title: String| {
        out.push(GStep {
            n: out.len() + 1,
            kind,
            location,
            title,
            expected: None,
            why_unknown: None,
        });
    };
    let o = &input.original;
    if input.clean_original {
        push(
            GStepKind::CleanOriginal,
            o.id(),
            format!(
                "Remove invisible characters and extra spaces in {} (the original)",
                friendly(o)
            ),
        );
    }
    for c in &input.copies {
        let l = &c.location;
        match c.action {
            CopyAction::Align => push(
                GStepKind::Align,
                l.id(),
                format!(
                    "In {}, replace values written differently with the original's spelling",
                    friendly(l)
                ),
            ),
            CopyAction::Sync => push(
                GStepKind::Sync,
                l.id(),
                format!(
                    "Set {} to the original value of each row's own {} row",
                    friendly(l),
                    o.table
                ),
            ),
            CopyAction::Link => push(
                GStepKind::Link,
                l.id(),
                format!(
                    "Add {} to {} pointing each row to the {} row with the same value",
                    r.link_column.get(&l.id()).cloned().unwrap_or_default(),
                    l.table,
                    o.table
                ),
            ),
            CopyAction::Ignore => {}
        }
    }
    out
}

fn loc_of<'a>(input: &'a GenericInput, id: &str) -> Option<&'a Location> {
    if input.original.id() == id {
        return Some(&input.original);
    }
    input
        .copies
        .iter()
        .find(|c| c.location.id() == id)
        .map(|c| &c.location)
}

/// The defining SELECT of a step.
pub fn select_sql(input: &GenericInput, r: &Resolved, s: &GStep) -> Option<String> {
    let l = loc_of(input, &s.location)?;
    match s.kind {
        GStepKind::CleanOriginal => clean_select(input, r),
        GStepKind::Align => Some(align_select(input, l, r.pk.get(&l.id())?)),
        GStepKind::Sync => sync_select(input, r, l, r.pk.get(&l.id())?),
        GStepKind::Link => Some(link_select(
            input,
            l,
            r.pk.get(&input.original.id())?.first()?,
        )),
    }
}

/// Read-only queries counting what each step leaves for a person.
fn review_sql(input: &GenericInput, r: &Resolved, s: &GStep) -> Vec<(String, String)> {
    let Some(l) = loc_of(input, &s.location) else {
        return vec![];
    };
    let mut out = Vec::new();
    match s.kind {
        GStepKind::Align => {
            let (joins, pick) = map_joins(input);
            let pk = r.pk.get(&l.id()).cloned().unwrap_or_default();
            let base = format!(
                "FROM {} AS src{}{joins}",
                l.table_sql(),
                keys(&l.expr("src"), "r", "k")
            );
            // Not among the original's values at any allowed level, or more than one original fits.
            out.push((
                format!(
                    "values in {} that match no single original value; they are not changed",
                    friendly(l)
                ),
                format!(
                    "WITH {} SELECT {}, r.x AS value {base} WHERE k.s <> '' AND {pick} IS NULL",
                    maps(input),
                    pk_select(&pk)
                ),
            ));
        }
        GStepKind::Sync => {
            if let Some(from) = sync_from(input, r, l) {
                let pk = r.pk.get(&l.id()).cloned().unwrap_or_default();
                out.push((
                    format!("rows of {} whose original row has no value; they are not changed", friendly(l)),
                    format!("SELECT {}, r.x AS value FROM {from} WHERE (tr.x IS NULL OR tk2.s = '') AND k.s <> ''", pk_select(&pk)),
                ));
            }
        }
        GStepKind::Link => {
            if let Some(opk) = r.pk.get(&input.original.id()).and_then(|p| p.first()) {
                out.push((
                    format!("values in {} that match no single {} row; they stay unlinked", friendly(l), input.original.table),
                    format!(
                        "WITH {} SELECT src.ctid::text AS row_ctid, r.x AS value FROM {} AS src{} \
                         LEFT JOIN ps ON ps.key = k.s AND k.s <> '' LEFT JOIN pc ON pc.key = k.c AND k.c <> '' LEFT JOIN pf ON pf.key = k.f AND k.f <> '' \
                         WHERE k.s <> '' AND COALESCE(ps.pk, pc.pk, pf.pk) IS NULL",
                        link_maps(input, opk),
                        l.table_sql(),
                        keys(&l.expr("src"), "r", "k")
                    ),
                ));
            }
        }
        GStepKind::CleanOriginal => {
            if r.original_unique {
                let pk = r.pk.get(&l.id()).cloned().unwrap_or_default();
                out.push((
                    format!("rows of {} that would collide with another row after cleaning; they are not changed", friendly(l)),
                    format!(
                        "WITH dup AS (SELECT k.s FROM {t} AS src{k} WHERE k.s <> '' GROUP BY k.s HAVING count(*) > 1) \
                         SELECT {}, r.x AS value FROM {t} AS src{k} WHERE k.s <> '' AND r.x <> k.s AND EXISTS (SELECT 1 FROM dup WHERE dup.s = k.s)",
                        pk_select(&pk),
                        t = l.table_sql(),
                        k = keys(&l.expr("src"), "r", "k"),
                    ),
                ));
            }
        }
    }
    out
}

/// Every query the preview runs (for guard tests).
pub fn all_read_sql(input: &GenericInput, r: &Resolved) -> Vec<String> {
    let mut v = Vec::new();
    for s in steps(input, r) {
        if let Some(sel) = select_sql(input, r, &s) {
            v.push(crate::plan::count_sql(&sel));
            v.push(sel);
        }
        for (_, q) in review_sql(input, r, &s) {
            v.push(crate::plan::count_sql(&q));
            v.push(q);
        }
    }
    v
}

async fn count(pool: &ReadOnlyPool, timeout: Duration, sql: String) -> Result<i64, MigrateError> {
    let q = GuardedQuery::new("migrate.generic.count", sql)?;
    let mut tx = pool.begin_long(timeout).await?;
    let row = tx.fetch_one(&q).await?;
    tx.finish().await?;
    row.try_get::<i64, _>(0)
        .map_err(|e| MigrateError::Invalid(e.to_string()))
}

pub async fn preview(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    input: GenericInput,
    created_at: String,
    on_progress: &(dyn Fn(&str) + Send + Sync),
) -> Result<GenericPlan, MigrateError> {
    let r = resolve(snap, &input)?;
    let timeout = Duration::from_secs(input.timeout_secs.max(1));
    let mut warnings = Vec::new();
    let mut reviews = Vec::new();
    let mut st = steps(&input, &r);
    for s in &mut st {
        on_progress(&s.title);
        if let Some(sel) = select_sql(&input, &r, s) {
            match count(pool, timeout, crate::plan::count_sql(&sel)).await {
                Ok(n) => s.expected = Some(n),
                Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                Err(e) => {
                    s.why_unknown = Some(e.to_string());
                    warnings.push(format!("Step {} could not be counted ({e}); the script runs it without a count check.", s.n));
                }
            }
        }
        for (title, q) in review_sql(&input, &r, s) {
            match count(pool, timeout, crate::plan::count_sql(&q)).await {
                Ok(n) if n > 0 => reviews.push(Review {
                    location: s.location.clone(),
                    title: format!("{} {title}", thousands(n)),
                    count: n,
                    list_sql: q,
                }),
                Ok(_) => {}
                Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                Err(e) => warnings.push(format!("{title}: not counted ({e})")),
            }
        }
    }
    let json = serde_json::to_string(&input).unwrap_or_default();
    let id = blake3::hash(format!("{json}{created_at}").as_bytes()).to_hex()[..8].to_owned();
    Ok(GenericPlan {
        id,
        database: snap.database.clone(),
        created_at,
        input,
        resolved: r,
        steps: st,
        reviews,
        warnings,
    })
}

// -------------------------------------------------------------- scripts ----

/// `1234567` → `1,234,567`.
pub fn thousands(n: i64) -> String {
    let d = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn notice(s: &str) -> String {
    s.replace('\'', "''").replace('%', "%%")
}

fn check(step: &GStep, what: &str) -> String {
    match step.expected {
        Some(e) => format!(
            "  IF n <> {e} THEN\n    RAISE EXCEPTION 'Strata step {}: {what} % rows, the preview counted {e}. The data changed since the preview; nothing was applied. Build a new plan in Strata.', n;\n  END IF;\n",
            step.n
        ),
        None => format!(
            "  RAISE NOTICE 'Strata step {}: {what} % rows (not checked against a preview)', n;\n",
            step.n
        ),
    }
}

fn pk_join(pk: &[String]) -> String {
    pk.iter()
        .map(|c| format!("u.{} = b.{}", ident(c), ident(c)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn backup(plan: &GenericPlan, s: &GStep, l: &Location) -> String {
    format!(
        "{}.{}",
        ident(&l.schema),
        ident(&format!("_strata_{}_step{}", plan.id, s.n))
    )
}

fn assign(plan: &GenericPlan, l: &Location) -> String {
    let ty = plan
        .resolved
        .col_type
        .get(&l.id())
        .cloned()
        .unwrap_or_default();
    let base = ty.to_ascii_lowercase();
    if base == "text" || base == "citext" || base.starts_with("character") || ty.is_empty() {
        "b.new_value".into()
    } else {
        format!("b.new_value::{ty}")
    }
}

fn step_sql(plan: &GenericPlan, s: &GStep) -> Option<String> {
    let input = &plan.input;
    let r = &plan.resolved;
    let l = loc_of(input, &s.location)?;
    let sel = select_sql(input, r, s)?;
    let mut out = format!("-- Step {}: {}\n", s.n, s.title);
    if let Some(e) = s.expected {
        let _ = writeln!(out, "-- Preview: {e} rows.");
    }
    match s.kind {
        GStepKind::Link => {
            let col = r.link_column.get(&l.id())?;
            let ty = r.original_pk_type.as_deref()?;
            let o = &input.original;
            let fk_name = format!("{}_{}_fkey", l.table, col);
            let _ = writeln!(
                out,
                "ALTER TABLE {} ADD COLUMN {} {ty};",
                l.table_sql(),
                ident(col)
            );
            let _ = writeln!(
                out,
                "DO $strata$\nDECLARE n bigint;\nBEGIN\n  UPDATE {} AS u SET {} = m.pk::{ty} FROM (\n{sel}\n  ) AS m WHERE u.tableoid = m.toid AND u.ctid = m.rid;\n  GET DIAGNOSTICS n = ROW_COUNT;\n{}  RAISE NOTICE 'Strata step {}: % rows of {} linked', n;\nEND\n$strata$;",
                l.table_sql(),
                ident(col),
                check(s, "linked"),
                s.n,
                notice(&friendly(l))
            );
            let _ = writeln!(
                out,
                "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) NOT VALID;\n-- ALTER TABLE {} VALIDATE CONSTRAINT {};  -- later, off-peak\n",
                l.table_sql(),
                ident(&fk_name),
                ident(col),
                o.table_sql(),
                ident(r.pk.get(&o.id())?.first()?),
                l.table_sql(),
                ident(&fk_name)
            );
        }
        _ => {
            let pk = r.pk.get(&l.id())?;
            let bak = backup(plan, s, l);
            let _ = writeln!(
                out,
                "-- Backup: the rows this step changes, with old and new values.\nCREATE TABLE {bak} AS\n{sel};"
            );
            let _ = writeln!(
                out,
                "DO $strata$\nDECLARE n bigint;\nBEGIN\n  SELECT count(*) INTO n FROM {bak};\n{}  UPDATE {} AS u SET {} = {} FROM {bak} AS b\n   WHERE {} AND u.{}::text COLLATE \"C\" IS NOT DISTINCT FROM b.old_value;\n  GET DIAGNOSTICS n = ROW_COUNT;\n{}  RAISE NOTICE 'Strata step {}: % rows changed in {}', n;\nEND\n$strata$;\n",
                check(s, "would change"),
                l.table_sql(),
                ident(&l.column),
                assign(plan, l),
                pk_join(pk),
                ident(&l.column),
                check(s, "changed"),
                s.n,
                notice(&friendly(l))
            );
        }
    }
    Some(out)
}

fn header(plan: &GenericPlan, what: &str) -> String {
    format!(
        "-- Strata migration: make every copy agree with {} ({what})\n-- Plan {} for database \"{}\", previewed {}.\n-- Generated by Strata, which only reads your database: nothing has been run.\n-- The script holds no row values. Run it with psql: psql \"$DATABASE_URL\" -f <file>\n\\set ON_ERROR_STOP on\nSET standard_conforming_strings = on;\n",
        friendly(&plan.input.original),
        plan.id,
        plan.database.replace('\n', " "),
        plan.created_at
    )
}

pub fn scripts(plan: &GenericPlan) -> Scripts {
    let mut body = String::from("BEGIN;\nSET LOCAL lock_timeout = '5s';\n\n");
    for s in &plan.steps {
        if let Some(x) = step_sql(plan, s) {
            body.push_str(&x);
            body.push('\n');
        }
    }
    let dry_run = format!(
        "{}-- DRY RUN: does every step, prints the counts, then ROLLBACK. Changes nothing.\n\n{body}ROLLBACK;\n",
        header(plan, "dry run")
    );
    let migrate = format!(
        "{}-- Run 1-dry-run.sql first. This file COMMITs.\n-- It stops and changes nothing if any count differs from the preview.\n\n{body}COMMIT;\n",
        header(plan, "migration")
    );
    let mut rb = format!(
        "{}-- Undo using the backup tables the migration created. Rows changed again since\n-- (by your applications) are left alone and counted.\n\nBEGIN;\n",
        header(plan, "rollback")
    );
    let mut drops = Vec::new();
    for s in plan.steps.iter().rev() {
        let Some(l) = loc_of(&plan.input, &s.location) else {
            continue;
        };
        if s.kind == GStepKind::Link {
            if let Some(col) = plan.resolved.link_column.get(&l.id()) {
                let _ = writeln!(
                    rb,
                    "-- Undo step {}\nALTER TABLE {} DROP CONSTRAINT IF EXISTS {};\nALTER TABLE {} DROP COLUMN IF EXISTS {};\n",
                    s.n,
                    l.table_sql(),
                    ident(&format!("{}_{}_fkey", l.table, col)),
                    l.table_sql(),
                    ident(col)
                );
            }
            continue;
        }
        let Some(pk) = plan.resolved.pk.get(&l.id()) else {
            continue;
        };
        let bak = backup(plan, s, l);
        drops.push(bak.clone());
        let old = if assign(plan, l) == "b.new_value" {
            "b.old_value".to_owned()
        } else {
            assign(plan, l).replace("new_value", "old_value")
        };
        let _ = writeln!(
            rb,
            "-- Undo step {}\nDO $strata$\nDECLARE n bigint; total bigint;\nBEGIN\n  SELECT count(*) INTO total FROM {bak};\n  UPDATE {} AS u SET {} = {old} FROM {bak} AS b\n   WHERE {} AND u.{}::text COLLATE \"C\" IS NOT DISTINCT FROM b.new_value;\n  GET DIAGNOSTICS n = ROW_COUNT;\n  RAISE NOTICE 'Strata undo step {}: % of % rows restored (the rest changed since)', n, total;\nEND\n$strata$;\n",
            s.n,
            l.table_sql(),
            ident(&l.column),
            pk_join(pk),
            ident(&l.column),
            s.n
        );
    }
    rb.push_str("COMMIT;\n\n-- When you no longer need to undo, drop the backup tables:\n");
    for d in drops {
        let _ = writeln!(rb, "-- DROP TABLE {d};");
    }
    let mut readme = format!(
        "# Migration plan {}: make every copy agree with `{}`\n\nDatabase: {}  \nPreviewed: {}\n\nStrata only reads your database. These files are for you to review and run.\n\n\
         ## How to run\n\n1. Read `2-migrate.sql`. Every step says what it changes.\n2. `psql \"$DATABASE_URL\" -f 1-dry-run.sql`: does everything, prints the counts, rolls back.\n3. If the counts match the table below, `psql \"$DATABASE_URL\" -f 2-migrate.sql`.\n4. To undo, `3-rollback.sql` (uses the backup tables).\n\n\
         If the data changes between the preview and the run, the migration stops with \"The data changed since the preview\" and nothing is applied.\n\n## Steps\n\n| # | Step | Rows |\n|---|---|---|\n",
        plan.id,
        friendly(&plan.input.original),
        plan.database,
        plan.created_at
    );
    for s in &plan.steps {
        let _ = writeln!(
            readme,
            "| {} | {} | {} |",
            s.n,
            s.title.replace('|', "/"),
            s.expected.map_or("not counted".into(), |n| n.to_string())
        );
    }
    if !plan.reviews.is_empty() {
        readme.push_str("\n## Left for a person (not changed by the script)\n\n");
        for r in &plan.reviews {
            let _ = writeln!(
                readme,
                "- {}\n\n  ```sql\n  {};\n  ```\n",
                r.title, r.list_sql
            );
        }
    }
    if !plan.warnings.is_empty() {
        readme.push_str("\n## Warnings\n\n");
        for w in &plan.warnings {
            let _ = writeln!(readme, "- {w}");
        }
    }
    Scripts {
        dry_run,
        migrate,
        rollback: rb,
        readme,
    }
}
