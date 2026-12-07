//! Consolidation plan: preview (read-only exact counts) and SQL scripts.
//!
//! Every step is defined once by a `SELECT` ([`select_sql`]). The preview runs
//! `SELECT count(*) FROM (<that select>)`; the migration script copies the same
//! select into a backup table, checks its row count against the preview, and
//! applies the change from that table, checking the updated row count again.
//! If either count differs, the script raises an error and the transaction
//! rolls back: nothing is applied unless the data is exactly what was reviewed.
//!
//! Step order matters and is fixed: clean the target → link sources by email →
//! fill empty target values from linked rows → clean other columns. Each step's
//! selection is unaffected by the steps before it (cleaning is idempotent, and
//! links are matched on cleaned values), so the preview counts stay exact.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use strata_pg_connector::{GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Table};

use crate::email::{LowerMode, sql_laterals};
use crate::profile::profile;
use crate::{Location, MigrateError, ident, is_text_type};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Clean the values in place (plain columns of tables with a primary key).
    Normalize,
    /// Add a column pointing at the target row with the same address.
    Link,
    /// The source already references the target table: compare, and
    /// optionally fill empty target values from it.
    Compare,
    Ignore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceInput {
    pub location: Location,
    pub action: Action,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanInput {
    pub target: Location,
    pub sources: Vec<SourceInput>,
    #[serde(default)]
    pub mode: LowerMode,
    /// Fill empty target values from `Compare` sources.
    #[serde(default)]
    pub fill_target: bool,
}

/// Facts from the catalog the SQL needs, resolved once.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resolved {
    pub target_pk: Vec<String>,
    pub target_pk_type: Option<String>,
    /// Location id → FK column referencing the target's primary key.
    pub fk: BTreeMap<String, String>,
    /// Location id → primary key columns of its table.
    pub pk: BTreeMap<String, Vec<String>>,
    /// Location id → name of the column a Link step adds.
    pub link_column: BTreeMap<String, String>,
    /// Location ids of source columns with a single-column unique index.
    pub unique_sources: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    NormalizeTarget,
    Link,
    FillTarget,
    NormalizeSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub n: usize,
    pub kind: StepKind,
    /// Location id the step changes (or links).
    pub location: String,
    pub title: String,
    /// Rows the step changes; None when the count could not be taken.
    pub expected: Option<i64>,
    pub why_unknown: Option<String>,
}

/// Something a person must decide; never changed by the script.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Review {
    pub location: String,
    pub title: String,
    pub count: i64,
    /// A read-only query that lists the rows.
    pub list_sql: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comparison {
    pub location: String,
    pub same: i64,
    pub differ: i64,
    pub target_empty: i64,
    pub source_empty_or_bad: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub id: String,
    pub database: String,
    pub created_at: String,
    pub input: PlanInput,
    pub resolved: Resolved,
    pub steps: Vec<Step>,
    pub reviews: Vec<Review>,
    pub comparisons: Vec<Comparison>,
    pub warnings: Vec<String>,
    /// Duplicate groups in the target (cleaned address → raw values). For the
    /// screen only; never written to the script files.
    pub duplicate_samples: Vec<(String, Vec<String>)>,
}

fn find_table<'a>(snap: &'a CatalogSnapshot, l: &Location) -> Option<&'a Table> {
    snap.tables
        .iter()
        .find(|t| t.schema == l.schema && t.name == l.table)
}

fn safe_type(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ','))
}

/// [`singular`] for other modules.
pub(crate) fn singular_pub(name: &str) -> String {
    singular(name)
}

fn singular(name: &str) -> String {
    let n = strata_evidence_sources::ids::snake(name);
    if let Some(s) = n.strip_suffix("ies") {
        format!("{s}y")
    } else if n.ends_with("ss") || n.ends_with("us") || n.ends_with("is") {
        n
    } else if let Some(s) = n.strip_suffix('s') {
        s.to_owned()
    } else {
        n
    }
}

/// FK column of `src` that references the target's single-column primary key.
fn fk_to_target(src: &Table, target: &Table) -> Option<String> {
    let [tp] = target.primary_key.as_slice() else {
        return None;
    };
    src.foreign_keys
        .iter()
        .find(|f| {
            f.ref_schema == target.schema
                && f.ref_table == target.name
                && f.columns.len() == 1
                && f.ref_columns.as_slice() == [tp.clone()]
        })
        .and_then(|f| f.columns.first().cloned())
}

/// The action Strata suggests for a source, with a one-line reason.
pub fn suggest_action(
    snap: &CatalogSnapshot,
    target: &Location,
    src: &Location,
) -> (Action, String) {
    let (Some(tt), Some(st)) = (find_table(snap, target), find_table(snap, src)) else {
        return (Action::Ignore, "table not in the catalog snapshot".into());
    };
    if src.same_table(target) {
        return if src.is_json() || st.primary_key.is_empty() {
            (Action::Ignore, "same table as the target".into())
        } else {
            (
                Action::Normalize,
                "same table as the target: clean it in place".into(),
            )
        };
    }
    if let Some(fk) = fk_to_target(st, tt) {
        return (
            Action::Compare,
            format!("already linked to {} through {fk}", target.table),
        );
    }
    if tt.primary_key.len() == 1 {
        (
            Action::Link,
            format!("no link to {} yet: match rows by address", target.table),
        )
    } else if !src.is_json() && !st.primary_key.is_empty() {
        (
            Action::Normalize,
            "target has no single-column primary key to link to".into(),
        )
    } else {
        (Action::Ignore, "cannot be linked or cleaned".into())
    }
}

/// Check the input against the catalog and resolve the facts the SQL needs.
pub fn resolve(snap: &CatalogSnapshot, input: &PlanInput) -> Result<Resolved, MigrateError> {
    let bad = |m: String| Err(MigrateError::Invalid(m));
    let t = &input.target;
    let Some(tt) = find_table(snap, t) else {
        return bad(format!("target table {}.{} not found", t.schema, t.table));
    };
    if t.is_json() {
        return bad("the target must be a plain column, not a key inside JSON".into());
    }
    let Some(tc) = tt.columns.iter().find(|c| c.name == t.column) else {
        return bad(format!("target column {} not found", t.id()));
    };
    if !is_text_type(&tc.data_type) {
        return bad(format!(
            "target column {} is {}, not text",
            t.id(),
            tc.data_type
        ));
    }
    if tt.primary_key.is_empty() {
        return bad(format!(
            "{}.{} has no primary key; Strata needs one to back up and undo changes",
            t.schema, t.table
        ));
    }
    let target_pk_type = match tt.primary_key.as_slice() {
        [p] => tt
            .columns
            .iter()
            .find(|c| &c.name == p)
            .map(|c| c.data_type.clone())
            .filter(|d| safe_type(d)),
        _ => None,
    };
    let mut r = Resolved {
        target_pk: tt.primary_key.clone(),
        target_pk_type,
        fk: BTreeMap::new(),
        pk: BTreeMap::new(),
        link_column: BTreeMap::new(),
        unique_sources: Vec::new(),
    };
    r.pk.insert(t.id(), tt.primary_key.clone());
    let mut seen = std::collections::BTreeSet::new();
    for s in &input.sources {
        let l = &s.location;
        if l.id() == t.id() {
            return bad(format!(
                "{} is the target; it cannot also be a source",
                l.id()
            ));
        }
        if !seen.insert(l.id()) {
            return bad(format!("{} is listed twice", l.id()));
        }
        let Some(st) = find_table(snap, l) else {
            return bad(format!("table of {} not found", l.id()));
        };
        r.pk.insert(l.id(), st.primary_key.clone());
        match s.action {
            Action::Ignore => {}
            Action::Normalize => {
                if l.is_json() {
                    return bad(format!(
                        "{}: values inside JSON can be linked or compared, not cleaned in place",
                        l.id()
                    ));
                }
                if st.primary_key.is_empty() {
                    return bad(format!(
                        "{}: its table has no primary key, so changes could not be undone",
                        l.id()
                    ));
                }
                let unique = st.indexes.iter().any(|i| {
                    i.unique
                        && i.valid
                        && !i.partial
                        && i.key_columns.as_slice() == [l.column.clone()]
                });
                if unique {
                    r.unique_sources.push(l.id());
                }
            }
            Action::Compare => match fk_to_target(st, tt) {
                Some(fk) => {
                    r.fk.insert(l.id(), fk);
                }
                None => {
                    return bad(format!(
                        "{}: no foreign key to {}.{}'s primary key, so there is nothing to compare with",
                        l.id(),
                        t.schema,
                        t.table
                    ));
                }
            },
            Action::Link => {
                if l.same_table(t) {
                    return bad(format!(
                        "{}: is in the target table; choose clean or ignore",
                        l.id()
                    ));
                }
                if r.target_pk_type.is_none() {
                    return bad(format!(
                        "{}: linking needs a single-column primary key on {}.{}",
                        l.id(),
                        t.schema,
                        t.table
                    ));
                }
                let base = format!("{}_{}", singular(&t.table), tt.primary_key[0]);
                let taken = |n: &str| {
                    st.columns.iter().any(|c| c.name == n)
                        || r.link_column.iter().any(|(id, c)| {
                            c == n && id.starts_with(&format!("{}.{}.", l.schema, l.table))
                        })
                };
                let mut name = base.clone();
                let mut k = 1;
                while taken(&name) {
                    name = if k == 1 {
                        format!("{base}_by_email")
                    } else {
                        format!("{base}_by_email_{k}")
                    };
                    k += 1;
                }
                r.link_column.insert(l.id(), name);
            }
        }
    }
    Ok(r)
}

// ------------------------------------------------------------- selects ----

fn lat(l: &Location, alias: &str, p: &str, mode: LowerMode) -> String {
    sql_laterals(&l.expr(alias), p, mode)
}

/// Cleaned target addresses that occur more than once (a person decides).
fn dup_cte(t: &Location, mode: LowerMode) -> String {
    format!(
        "dup AS (SELECT n.n FROM {} AS src{} WHERE k.ok GROUP BY n.n HAVING count(*) > 1)",
        t.table_sql(),
        lat(t, "src", "", mode)
    )
}

fn pk_select(pk: &[String]) -> String {
    pk.iter()
        .map(|c| format!("src.{} AS {}", ident(c), ident(c)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Rows a clean-in-place step changes: primary key, old text, new text.
fn normalize_select(l: &Location, pk: &[String], exclude_dups: bool, mode: LowerMode) -> String {
    let (with, cond) = if exclude_dups {
        (
            format!("WITH {} ", dup_cte(l, mode)),
            " AND NOT EXISTS (SELECT 1 FROM dup WHERE dup.n = n.n)",
        )
    } else {
        (String::new(), "")
    };
    format!(
        "{with}SELECT {}, r.x AS old_value, n.n AS new_value FROM {} AS src{} WHERE k.ok AND k.cat <> 'clean'{cond}",
        pk_select(pk),
        l.table_sql(),
        lat(l, "src", "", mode)
    )
}

fn tgt_cte(t: &Location, pk: &str, mode: LowerMode) -> String {
    format!(
        "tgt AS (SELECT n.n, min(src.{}::text) AS pk, count(*) AS c FROM {} AS src{} WHERE k.ok GROUP BY n.n)",
        ident(pk),
        t.table_sql(),
        lat(t, "src", "", mode)
    )
}

/// Source rows whose cleaned address matches exactly one target row.
fn link_select(t: &Location, tpk: &str, l: &Location, mode: LowerMode) -> String {
    format!(
        "WITH {} SELECT src.tableoid AS toid, src.ctid AS rid, tgt.pk FROM {} AS src{} JOIN tgt ON tgt.n = n.n AND tgt.c = 1 WHERE k.ok",
        tgt_cte(t, tpk, mode),
        l.table_sql(),
        lat(l, "src", "", mode)
    )
}

fn fill_ctes(input: &PlanInput, r: &Resolved) -> Option<String> {
    let mode = input.mode;
    let parts: Vec<String> = input
        .sources
        .iter()
        .filter(|s| s.action == Action::Compare)
        .filter_map(|s| {
            let fk = r.fk.get(&s.location.id())?;
            Some(format!(
                "SELECT src.{fk}::text AS id, n.n FROM {} AS src{} WHERE k.ok AND src.{fk} IS NOT NULL",
                s.location.table_sql(),
                lat(&s.location, "src", "", mode),
                fk = ident(fk)
            ))
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let t = &input.target;
    Some(format!(
        "cand AS ({}), per AS (SELECT id, min(n) AS n, count(DISTINCT n) AS c FROM cand GROUP BY id), \
         uniq AS (SELECT n FROM per WHERE c = 1 GROUP BY n HAVING count(*) = 1), \
         have AS (SELECT n.n FROM {} AS src{} WHERE k.ok)",
        parts.join(" UNION ALL "),
        t.table_sql(),
        lat(t, "src", "", mode)
    ))
}

/// Empty target rows that get the one address all linked rows agree on, when
/// no other target row has it and no other empty row would get it too.
fn fill_select(input: &PlanInput, r: &Resolved) -> Option<String> {
    let [tpk] = r.target_pk.as_slice() else {
        return None;
    };
    let ctes = fill_ctes(input, r)?;
    let t = &input.target;
    Some(format!(
        "WITH {ctes} SELECT {}, r.x AS old_value, per.n AS new_value FROM {} AS src{} JOIN per ON per.id = src.{}::text \
         WHERE k.cat IN ('null', 'empty') AND per.c = 1 AND EXISTS (SELECT 1 FROM uniq WHERE uniq.n = per.n) \
         AND NOT EXISTS (SELECT 1 FROM have WHERE have.n = per.n)",
        pk_select(&r.target_pk),
        t.table_sql(),
        lat(t, "src", "", input.mode),
        ident(tpk)
    ))
}

/// The defining SELECT of a step (see the module docs).
pub fn select_sql(input: &PlanInput, r: &Resolved, step: &Step) -> Option<String> {
    let mode = input.mode;
    let t = &input.target;
    match step.kind {
        StepKind::NormalizeTarget => Some(normalize_select(t, &r.target_pk, true, mode)),
        StepKind::Link => {
            let l = &input
                .sources
                .iter()
                .find(|s| s.location.id() == step.location)?
                .location;
            Some(link_select(t, r.target_pk.first()?, l, mode))
        }
        StepKind::FillTarget => fill_select(input, r),
        StepKind::NormalizeSource => {
            let l = &input
                .sources
                .iter()
                .find(|s| s.location.id() == step.location)?
                .location;
            let pk = r.pk.get(&l.id())?;
            Some(normalize_select(
                l,
                pk,
                r.unique_sources.contains(&l.id()),
                mode,
            ))
        }
    }
}

pub fn count_sql(select: &str) -> String {
    format!("SELECT count(*)::bigint FROM ({select}) AS q")
}

/// A place as a person reads it: `users.email`, `events.payload → customer.email`
/// (schema shown only when it is not `public`).
pub fn friendly(l: &Location) -> String {
    let t = if l.schema == "public" {
        l.table.clone()
    } else {
        format!("{}.{}", l.schema, l.table)
    };
    if l.json_path.is_empty() {
        format!("{t}.{}", l.column)
    } else {
        format!("{t}.{} → {}", l.column, l.json_path.join("."))
    }
}

/// The steps the input asks for, in execution order (counts not yet taken).
pub fn steps(input: &PlanInput, r: &Resolved) -> Vec<Step> {
    let mut out = Vec::new();
    let mut push = |kind, location: String, title: String| {
        out.push(Step {
            n: out.len() + 1,
            kind,
            location,
            title,
            expected: None,
            why_unknown: None,
        });
    };
    let t = &input.target;
    push(
        StepKind::NormalizeTarget,
        t.id(),
        format!(
            "Clean the addresses in {} (the column to keep)",
            friendly(t)
        ),
    );
    for s in input.sources.iter().filter(|s| s.action == Action::Link) {
        let col = r
            .link_column
            .get(&s.location.id())
            .cloned()
            .unwrap_or_default();
        push(
            StepKind::Link,
            s.location.id(),
            format!(
                "Add a {col} column to {} that points each row of {} to the {} row with the same address",
                s.location.table,
                friendly(&s.location),
                t.table
            ),
        );
    }
    if input.fill_target && input.sources.iter().any(|s| s.action == Action::Compare) {
        push(
            StepKind::FillTarget,
            t.id(),
            format!("Fill empty {} from the rows that point to it", friendly(t)),
        );
    }
    for s in input
        .sources
        .iter()
        .filter(|s| s.action == Action::Normalize)
    {
        push(
            StepKind::NormalizeSource,
            s.location.id(),
            format!("Clean the addresses in {}", friendly(&s.location)),
        );
    }
    out
}

fn review_list_sql(l: &Location, pk: &[String], cats: &str, mode: LowerMode) -> String {
    let id = if pk.is_empty() {
        "src.ctid::text AS row_ctid".to_owned()
    } else {
        pk_select(pk)
    };
    format!(
        "SELECT {id}, r.x AS value, k.cat AS problem FROM {} AS src{} WHERE k.cat IN ({cats})",
        l.table_sql(),
        lat(l, "src", "", mode)
    )
}

async fn count(pool: &ReadOnlyPool, sql: String) -> Result<i64, MigrateError> {
    let q = GuardedQuery::new("migrate.plan.count", sql)?;
    let mut tx = pool.begin().await?;
    let row = tx.fetch_one(&q).await?;
    tx.finish().await?;
    row.try_get::<i64, _>(0)
        .map_err(|e| MigrateError::Invalid(e.to_string()))
}

async fn row_i64s(pool: &ReadOnlyPool, sql: String, n: usize) -> Result<Vec<i64>, MigrateError> {
    let q = GuardedQuery::new("migrate.plan.stats", sql)?;
    let mut tx = pool.begin().await?;
    let row = tx.fetch_one(&q).await?;
    tx.finish().await?;
    Ok((0..n)
        .map(|i| row.try_get::<i64, _>(i).unwrap_or(0))
        .collect())
}

fn plan_id(input: &PlanInput, at: &str) -> String {
    let json = serde_json::to_string(input).unwrap_or_default();
    blake3::hash(format!("{json}{at}").as_bytes()).to_hex()[..8].to_owned()
}

/// Build the plan: resolve, then take every count with read-only queries.
pub async fn preview(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    input: PlanInput,
    created_at: String,
    on_progress: &(dyn Fn(&str) + Send + Sync),
) -> Result<Plan, MigrateError> {
    let r = resolve(snap, &input)?;
    let mode = input.mode;
    let t = input.target.clone();
    let mut warnings = Vec::new();
    let mut reviews = Vec::new();

    // Steps and their exact counts.
    let mut steps = steps(&input, &r);
    for s in &mut steps {
        on_progress(&s.title);
        let Some(sel) = select_sql(&input, &r, s) else {
            continue;
        };
        match count(pool, count_sql(&sel)).await {
            Ok(n) => s.expected = Some(n),
            Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
            Err(e) => {
                s.why_unknown = Some(e.to_string());
                warnings.push(format!(
                    "Step {} could not be counted ({e}). The script will run it without checking the count.",
                    s.n
                ));
            }
        }
    }

    // Values a person must look at, per location.
    let mut locs = vec![t.clone()];
    locs.extend(
        input
            .sources
            .iter()
            .filter(|s| s.action != Action::Ignore)
            .map(|s| s.location.clone()),
    );
    for l in &locs {
        on_progress(&format!("Measuring {}", l.id()));
        match profile(pool, l, mode).await {
            Ok(p) => {
                let pk = r.pk.get(&l.id()).cloned().unwrap_or_default();
                let multiple = p.count(crate::Category::Multiple);
                let invalid = p.count(crate::Category::Invalid);
                if multiple > 0 {
                    reviews.push(Review {
                        location: l.id(),
                        title: format!("{multiple} values hold more than one address"),
                        count: multiple,
                        list_sql: review_list_sql(l, &pk, "'multiple'", mode),
                    });
                }
                if invalid > 0 {
                    reviews.push(Review {
                        location: l.id(),
                        title: format!("{invalid} values are not a valid address after cleaning"),
                        count: invalid,
                        list_sql: review_list_sql(l, &pk, "'invalid'", mode),
                    });
                }
            }
            Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
            Err(e) => warnings.push(format!("{} could not be measured: {e}", l.id())),
        }
    }

    // Duplicates in the target: never merged automatically.
    on_progress("Looking for duplicate addresses in the target");
    let dup_stats = format!(
        "SELECT count(*)::bigint, coalesce(sum(c), 0)::bigint FROM (SELECT n.n, count(*) AS c FROM {} AS src{} WHERE k.ok GROUP BY n.n HAVING count(*) > 1) AS d",
        t.table_sql(),
        lat(&t, "src", "", mode)
    );
    let mut duplicate_samples = Vec::new();
    match row_i64s(pool, dup_stats, 2).await {
        Ok(v) if v[0] > 0 => {
            reviews.push(Review {
                location: t.id(),
                title: format!(
                    "{} addresses are shared by {} rows after cleaning (for example two accounts that differ only in upper case). These rows are not changed.",
                    v[0], v[1]
                ),
                count: v[1],
                list_sql: format!(
                    "WITH {} SELECT {}, r.x AS value, n.n AS cleaned FROM {} AS src{} WHERE EXISTS (SELECT 1 FROM dup WHERE dup.n = n.n) ORDER BY n.n",
                    dup_cte(&t, mode),
                    pk_select(&r.target_pk),
                    t.table_sql(),
                    lat(&t, "src", "", mode)
                ),
            });
            let q = GuardedQuery::new(
                "migrate.plan.dups",
                format!(
                    "SELECT n.n, array_agg(r.x) FROM {} AS src{} WHERE k.ok GROUP BY n.n HAVING count(*) > 1 LIMIT 10",
                    t.table_sql(),
                    lat(&t, "src", "", mode)
                ),
            )?;
            let mut tx = pool.begin().await?;
            for row in tx.fetch_all(&q).await? {
                let n: String = row.try_get(0).unwrap_or_default();
                let raws: Vec<String> = row.try_get(1).unwrap_or_default();
                duplicate_samples.push((n, raws));
            }
            tx.finish().await?;
        }
        Ok(_) => {}
        Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
        Err(e) => warnings.push(format!("duplicates could not be counted: {e}")),
    }

    // Links: what did not match.
    if let Some(tpk) = r.target_pk.first() {
        for s in input.sources.iter().filter(|s| s.action == Action::Link) {
            let l = &s.location;
            on_progress(&format!("Matching {}", l.id()));
            let sql = format!(
                "WITH {} SELECT count(*) FILTER (WHERE k.ok AND tgt.c > 1)::bigint, count(*) FILTER (WHERE k.ok AND tgt.n IS NULL)::bigint FROM {} AS src{} LEFT JOIN tgt ON tgt.n = n.n",
                tgt_cte(&t, tpk, mode),
                l.table_sql(),
                lat(l, "src", "", mode)
            );
            match row_i64s(pool, sql, 2).await {
                Ok(v) => {
                    let pk = r.pk.get(&l.id()).cloned().unwrap_or_default();
                    let id = if pk.is_empty() {
                        "src.ctid::text AS row_ctid".to_owned()
                    } else {
                        pk_select(&pk)
                    };
                    if v[1] > 0 {
                        reviews.push(Review {
                            location: l.id(),
                            title: format!(
                                "{} valid addresses match no {} row; they stay unlinked",
                                v[1], t.table
                            ),
                            count: v[1],
                            list_sql: format!(
                                "WITH {} SELECT {id}, n.n AS address FROM {} AS src{} WHERE k.ok AND NOT EXISTS (SELECT 1 FROM tgt WHERE tgt.n = n.n)",
                                tgt_cte(&t, tpk, mode),
                                l.table_sql(),
                                lat(l, "src", "", mode)
                            ),
                        });
                    }
                    if v[0] > 0 {
                        reviews.push(Review {
                            location: l.id(),
                            title: format!(
                                "{} addresses match several {} rows (duplicates); they stay unlinked",
                                v[0], t.table
                            ),
                            count: v[0],
                            list_sql: format!(
                                "WITH {} SELECT {id}, n.n AS address FROM {} AS src{} JOIN tgt ON tgt.n = n.n AND tgt.c > 1 WHERE k.ok",
                                tgt_cte(&t, tpk, mode),
                                l.table_sql(),
                                lat(l, "src", "", mode)
                            ),
                        });
                    }
                }
                Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                Err(e) => warnings.push(format!("{}: matches could not be counted: {e}", l.id())),
            }
        }
    }

    // Comparisons for sources that already reference the target.
    let mut comparisons = Vec::new();
    if let Some(tpk) = r.target_pk.first() {
        for s in input.sources.iter().filter(|s| s.action == Action::Compare) {
            let l = &s.location;
            let Some(fk) = r.fk.get(&l.id()) else {
                continue;
            };
            on_progress(&format!("Comparing {}", l.id()));
            let sql = format!(
                "SELECT count(*) FILTER (WHERE k.ok AND tk.ok AND n.n = tn.n)::bigint, \
                 count(*) FILTER (WHERE k.ok AND tk.ok AND n.n <> tn.n)::bigint, \
                 count(*) FILTER (WHERE k.ok AND tk.cat IN ('null', 'empty'))::bigint, \
                 count(*) FILTER (WHERE NOT k.ok)::bigint \
                 FROM {} AS src{} JOIN {} AS t ON t.{} = src.{}{}",
                l.table_sql(),
                lat(l, "src", "", mode),
                t.table_sql(),
                ident(tpk),
                ident(fk),
                lat(&t, "t", "t", mode)
            );
            match row_i64s(pool, sql, 4).await {
                Ok(v) => {
                    if v[1] > 0 {
                        reviews.push(Review {
                            location: l.id(),
                            title: format!(
                                "{} rows hold a different address than the {} row they reference",
                                v[1], t.table
                            ),
                            count: v[1],
                            list_sql: format!(
                                "SELECT src.{fk} AS {tpk_alias}, n.n AS here, tn.n AS in_target FROM {} AS src{} JOIN {} AS t ON t.{} = src.{fk}{} WHERE k.ok AND tk.ok AND n.n <> tn.n",
                                l.table_sql(),
                                lat(l, "src", "", mode),
                                t.table_sql(),
                                ident(tpk),
                                lat(&t, "t", "t", mode),
                                fk = ident(fk),
                                tpk_alias = ident(&format!("{}_{}", t.table, tpk)),
                            ),
                        });
                    }
                    comparisons.push(Comparison {
                        location: l.id(),
                        same: v[0],
                        differ: v[1],
                        target_empty: v[2],
                        source_empty_or_bad: v[3],
                    });
                }
                Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
                Err(e) => warnings.push(format!("{}: comparison failed: {e}", l.id())),
            }
        }
    }

    let database = snap.database.clone();
    Ok(Plan {
        id: plan_id(&input, &created_at),
        database,
        created_at,
        input,
        resolved: r,
        steps,
        reviews,
        comparisons,
        warnings,
        duplicate_samples,
    })
}

// -------------------------------------------------------------- scripts ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scripts {
    pub dry_run: String,
    pub migrate: String,
    pub rollback: String,
    pub readme: String,
}

fn backup_name(plan: &Plan, step: &Step) -> (String, String) {
    let schema = location_of(plan, &step.location)
        .map_or_else(|| plan.input.target.schema.clone(), |l| l.schema);
    (schema, format!("_strata_{}_step{}", plan.id, step.n))
}

fn backup_sql(plan: &Plan, step: &Step) -> String {
    let (s, n) = backup_name(plan, step);
    format!("{}.{}", ident(&s), ident(&n))
}

fn location_of(plan: &Plan, id: &str) -> Option<Location> {
    if plan.input.target.id() == id {
        return Some(plan.input.target.clone());
    }
    plan.input
        .sources
        .iter()
        .find(|s| s.location.id() == id)
        .map(|s| s.location.clone())
}

/// Text inside a RAISE format string: quotes doubled, `%` escaped.
fn notice_text(s: &str) -> String {
    s.replace('\'', "''").replace('%', "%%")
}

fn check_block(step: &Step, what: &str, n_var: &str) -> String {
    match step.expected {
        Some(e) => format!(
            "  IF {n_var} <> {e} THEN\n    RAISE EXCEPTION 'Strata step {}: {what} % rows, the preview counted {e}. The data changed since the preview; nothing was applied. Build a new plan in Strata.', {n_var};\n  END IF;\n",
            step.n
        ),
        None => format!(
            "  -- No expected count for this step (the preview could not count it).\n  RAISE NOTICE 'Strata step {}: {what} % rows (not checked against a preview)', {n_var};\n",
            step.n
        ),
    }
}

fn pk_join(pk: &[String], a: &str, b: &str) -> String {
    pk.iter()
        .map(|c| format!("{a}.{} = {b}.{}", ident(c), ident(c)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn step_sql(plan: &Plan, step: &Step) -> Option<String> {
    let input = &plan.input;
    let r = &plan.resolved;
    let sel = select_sql(input, r, step)?;
    let mut out = String::new();
    let _ = writeln!(out, "-- Step {}: {}", step.n, step.title);
    if let Some(e) = step.expected {
        let _ = writeln!(out, "-- Preview: {e} rows.");
    }
    match step.kind {
        StepKind::NormalizeTarget | StepKind::FillTarget | StepKind::NormalizeSource => {
            let l = location_of(plan, &step.location)?;
            let pk = r.pk.get(&l.id())?;
            let bak = backup_sql(plan, step);
            let _ = writeln!(
                out,
                "-- Backup: the rows this step changes, with their old and new values ({bak}).\nCREATE TABLE {bak} AS\n{sel};"
            );
            let _ = writeln!(out, "DO $strata$\nDECLARE n bigint;\nBEGIN");
            let _ = writeln!(out, "  SELECT count(*) INTO n FROM {bak};");
            out.push_str(&check_block(step, "would change", "n"));
            let _ = writeln!(
                out,
                "  UPDATE {} AS u SET {} = b.new_value FROM {bak} AS b\n   WHERE {} AND u.{}::text COLLATE \"C\" IS NOT DISTINCT FROM b.old_value;",
                l.table_sql(),
                ident(&l.column),
                pk_join(pk, "u", "b"),
                ident(&l.column)
            );
            let _ = writeln!(out, "  GET DIAGNOSTICS n = ROW_COUNT;");
            out.push_str(&check_block(step, "changed", "n"));
            let _ = writeln!(
                out,
                "  RAISE NOTICE 'Strata step {}: % rows changed in {}', n;\nEND\n$strata$;\n",
                step.n,
                notice_text(&l.id())
            );
        }
        StepKind::Link => {
            let l = location_of(plan, &step.location)?;
            let col = r.link_column.get(&l.id())?;
            let ty = r.target_pk_type.as_deref()?;
            let t = &input.target;
            let fk_name = format!("{}_{}_fkey", l.table, col);
            let _ = writeln!(
                out,
                "ALTER TABLE {} ADD COLUMN {} {ty};",
                l.table_sql(),
                ident(col)
            );
            let _ = writeln!(out, "DO $strata$\nDECLARE n bigint;\nBEGIN");
            let _ = writeln!(
                out,
                "  UPDATE {} AS u SET {} = m.pk::{ty} FROM (\n{sel}\n  ) AS m WHERE u.tableoid = m.toid AND u.ctid = m.rid;",
                l.table_sql(),
                ident(col)
            );
            let _ = writeln!(out, "  GET DIAGNOSTICS n = ROW_COUNT;");
            out.push_str(&check_block(step, "linked", "n"));
            let _ = writeln!(
                out,
                "  RAISE NOTICE 'Strata step {}: % rows of {} linked', n;\nEND\n$strata$;",
                step.n,
                notice_text(&l.id())
            );
            let _ = writeln!(
                out,
                "-- NOT VALID: checks new writes now; existing rows are already correct. Validate later, off-peak:\nALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) NOT VALID;\n-- ALTER TABLE {} VALIDATE CONSTRAINT {};\n-- CREATE INDEX CONCURRENTLY ON {} ({});  -- outside a transaction\n",
                l.table_sql(),
                ident(&fk_name),
                ident(col),
                t.table_sql(),
                ident(r.target_pk.first()?),
                l.table_sql(),
                ident(&fk_name),
                l.table_sql(),
                ident(col)
            );
        }
    }
    Some(out)
}

fn header(plan: &Plan, what: &str) -> String {
    let t = &plan.input.target;
    format!(
        "-- Strata field migration: emails into {} ({what})\n\
         -- Plan {} for database \"{}\", previewed {}.\n\
         -- Generated by Strata, which only reads your database: nothing has been run.\n\
         -- The script holds no row values. Run it with psql: psql \"$DATABASE_URL\" -f <file>\n\
         \\set ON_ERROR_STOP on\n\
         SET standard_conforming_strings = on;\n",
        t.id(),
        plan.id,
        plan.database.replace('\n', " "),
        plan.created_at
    )
}

fn body(plan: &Plan) -> String {
    let mut out = String::from("BEGIN;\nSET LOCAL lock_timeout = '5s';\n\n");
    for s in &plan.steps {
        if let Some(sql) = step_sql(plan, s) {
            out.push_str(&sql);
            out.push('\n');
        }
    }
    out
}

/// The three SQL files and a README. Pure: same plan → same text.
pub fn scripts(plan: &Plan) -> Scripts {
    let b = body(plan);
    let dry_run = format!(
        "{}-- DRY RUN: does every step, prints the counts, then ROLLBACK. Changes nothing.\n\n{b}ROLLBACK;\n",
        header(plan, "dry run")
    );
    let migrate = format!(
        "{}-- Run 1-dry-run.sql first. This file COMMITs.\n-- It stops and changes nothing if any count differs from the preview.\n\n{b}COMMIT;\n",
        header(plan, "migration")
    );

    let mut rb = format!(
        "{}-- Undo the migration using the backup tables it created. Rows changed again\n-- since the migration (by your application) are left alone and counted.\n\nBEGIN;\n",
        header(plan, "rollback")
    );
    let mut drops = Vec::new();
    for s in plan.steps.iter().rev() {
        let Some(l) = location_of(plan, &s.location) else {
            continue;
        };
        match s.kind {
            StepKind::Link => {
                if let Some(col) = plan.resolved.link_column.get(&l.id()) {
                    let fk_name = format!("{}_{}_fkey", l.table, col);
                    let _ = writeln!(
                        rb,
                        "-- Undo step {}: remove the link column.\nALTER TABLE {} DROP CONSTRAINT IF EXISTS {};\nALTER TABLE {} DROP COLUMN IF EXISTS {};\n",
                        s.n,
                        l.table_sql(),
                        ident(&fk_name),
                        l.table_sql(),
                        ident(col)
                    );
                }
            }
            _ => {
                let Some(pk) = plan.resolved.pk.get(&l.id()) else {
                    continue;
                };
                let bak = backup_sql(plan, s);
                drops.push(bak.clone());
                let _ = writeln!(
                    rb,
                    "-- Undo step {}: {}\nDO $strata$\nDECLARE n bigint; total bigint;\nBEGIN\n  SELECT count(*) INTO total FROM {bak};\n  UPDATE {} AS u SET {} = b.old_value FROM {bak} AS b\n   WHERE {} AND u.{}::text COLLATE \"C\" IS NOT DISTINCT FROM b.new_value;\n  GET DIAGNOSTICS n = ROW_COUNT;\n  RAISE NOTICE 'Strata undo step {}: % of % rows restored (the rest changed since)', n, total;\nEND\n$strata$;\n",
                    s.n,
                    s.title.replace('\n', " "),
                    l.table_sql(),
                    ident(&l.column),
                    pk_join(pk, "u", "b"),
                    ident(&l.column),
                    s.n
                );
            }
        }
    }
    rb.push_str("COMMIT;\n\n-- When you no longer need to undo, drop the backup tables:\n");
    for d in drops {
        let _ = writeln!(rb, "-- DROP TABLE {d};");
    }

    let mut readme = format!(
        "# Email migration plan {}\n\nDatabase: {}  \nTarget: `{}`  \nPreviewed: {}  \nLowercase: {}\n\n\
         Strata only reads your database. These files are for you to review and run.\n\n\
         ## How to run\n\n\
         1. Read `2-migrate.sql`. Every step says what it changes.\n\
         2. Run `psql \"$DATABASE_URL\" -f 1-dry-run.sql`. It does everything, prints the counts, and rolls back.\n\
         3. If the counts match the table below, run `psql \"$DATABASE_URL\" -f 2-migrate.sql`.\n\
         4. To undo, run `3-rollback.sql` (uses the backup tables the migration created).\n\n\
         If the data changes between the preview and the run, the migration stops with\n\
         \"The data changed since the preview\" and nothing is applied. Build a new plan.\n\n\
         ## Steps\n\n| # | Step | Rows |\n|---|---|---|\n",
        plan.id,
        plan.database,
        plan.input.target.id(),
        plan.created_at,
        match plan.input.mode {
            LowerMode::Whole => "whole address",
            LowerMode::DomainOnly => "domain only",
        }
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
                "- `{}`: {}\n\n  ```sql\n  {};\n  ```\n",
                r.location, r.title, r.list_sql
            );
        }
    }
    if !plan.warnings.is_empty() {
        readme.push_str("\n## Warnings\n\n");
        for w in &plan.warnings {
            let _ = writeln!(readme, "- {w}");
        }
    }
    readme.push_str(
        "\n## Notes\n\n\
         - Cleaning removes invisible characters, outer spaces, `mailto:` and `Name <...>` wrappers, then lowercases (ASCII only).\n\
         - Values with two addresses, invalid values and duplicate accounts are never changed.\n\
         - Backup tables are named `_strata_<plan>_step<N>` and hold the changed rows' keys with old and new values.\n\
         - A unique index that ignores case (citext, `lower(email)`) can still reject a change; the migration then stops and nothing is applied.\n",
    );
    Scripts {
        dry_run,
        migrate,
        rollback: rb,
        readme,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singular_names() {
        assert_eq!(singular("users"), "user");
        assert_eq!(singular("companies"), "company");
        assert_eq!(singular("address"), "address");
    }

    #[test]
    fn type_check() {
        assert!(safe_type("bigint"));
        assert!(safe_type("character varying(36)"));
        assert!(!safe_type("int; drop"));
    }
}
