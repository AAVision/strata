//! Row health check: compares one row with the rest of its table and with
//! common sense. Read-only. Column statistics come from PostgreSQL's own
//! `pg_stats` (what the planner knows: empty rate, common values and their
//! shares, value ranges), so checking a row costs one catalog query, not a
//! table scan. Duplicate checks run only when an index makes them cheap.
//!
//! Every finding is phrased for a person and says what it compared against.
//! Values are shown masked, as in the rest of Séance.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use strata_eras::axis::parse_pg_timestamp;
use strata_eras::pg::parse_array_literal;
use strata_evidence_sources::ids::snake;
use strata_pg_connector::explain::{CostPolicy, fetch_all_checked};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Column, Table};

use crate::mask::{mask, sensitive_name};
use crate::{SeanceError, sql};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Probably wrong.
    Bad,
    /// Unusual; worth a look.
    Warn,
    /// Good to know.
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub level: Level,
    pub column: Option<String>,
    pub title: String,
    /// What it was compared against, in plain words.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckUp {
    pub found: bool,
    pub findings: Vec<Finding>,
    pub columns_checked: usize,
    /// Columns PostgreSQL has statistics for (needs ANALYZE to have run).
    pub columns_with_stats: usize,
    pub notes: Vec<String>,
    pub queries: u32,
}

/// What `pg_stats` says about one column.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColStats {
    pub null_frac: f64,
    /// Positive: number of distinct values; negative: fraction of rows (−1 = unique).
    pub n_distinct: f64,
    pub mcv: Vec<String>,
    pub mcf: Vec<f64>,
    pub histogram: Vec<String>,
}

const STATS_SQL: &str = "SELECT attname::text, null_frac::float8, n_distinct::float8, most_common_vals::text, \
     most_common_freqs::text, histogram_bounds::text FROM pg_catalog.pg_stats \
     WHERE schemaname = $1 AND tablename = $2";

const PLACEHOLDERS: &[&str] = &[
    "null",
    "none",
    "nil",
    "undefined",
    "n/a",
    "na",
    "-",
    "--",
    "?",
    "tbd",
    "todo",
    "test",
    "xxx",
    "unknown",
];

fn is_time_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.starts_with("timestamp") || t == "date"
}

fn is_number_type(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().split('(').next().unwrap_or(""),
        "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision" | "decimal"
    )
}

fn is_text_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t == "text" || t == "citext" || t.starts_with("character")
}

fn parse_time(t: &str, v: &str) -> Option<i64> {
    if t.eq_ignore_ascii_case("date") {
        parse_pg_timestamp(&format!("{v} 00:00:00+00"))
    } else {
        parse_pg_timestamp(v)
    }
}

fn pct(x: f64) -> String {
    if x > 0.0 && x < 0.001 {
        "under 0.1%".into()
    } else if (0.995..1.0).contains(&x) {
        "over 99%".into()
    } else {
        format!("{:.1}%", x * 100.0).replace(".0%", "%")
    }
}

fn day(us: i64) -> String {
    strata_eras::axis::format_micros(us)
        .get(..10)
        .unwrap_or_default()
        .to_owned()
}

/// Checks that need only the row's own values and the column statistics.
/// Pure, so it is unit-tested without a database.
pub fn check_values(
    t: &Table,
    values: &HashMap<String, Option<String>>,
    stats: &HashMap<String, ColStats>,
    now_us: i64,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let big_enough = t.row_estimate >= 100.0;
    let pk: Vec<&str> = t.primary_key.iter().map(String::as_str).collect();
    for c in &t.columns {
        if pk.contains(&c.name.as_str()) {
            continue;
        }
        let v = values.get(&c.name).cloned().flatten();
        let st = stats.get(&c.name);
        let col = Some(c.name.clone());
        let shown = |x: &str| mask(&c.name, Some(x));

        // Empty or filled against the table's habit.
        if let Some(st) = st.filter(|_| big_enough) {
            match &v {
                None if st.null_frac < 0.01 => out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!("{} is empty, but almost every row fills it in", c.name),
                    detail: format!("Only {} of rows leave it empty.", pct(st.null_frac)),
                }),
                Some(_) if st.null_frac > 0.99 => out.push(Finding {
                    level: Level::Info,
                    column: col.clone(),
                    title: format!(
                        "{} is filled in, but almost every other row leaves it empty",
                        c.name
                    ),
                    detail: format!("{} of rows leave it empty.", pct(st.null_frac)),
                }),
                _ => {}
            }
        }
        let Some(v) = v else { continue };

        // Text that looks like a placeholder or has stray spaces / control characters.
        if is_text_type(&c.data_type) {
            let trimmed = v.trim();
            if PLACEHOLDERS.contains(&trimmed.to_ascii_lowercase().as_str()) {
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!("{} holds the placeholder text “{}”", c.name, shown(trimmed)),
                    detail: "A word standing in for “no value”. Code reading it may treat it as real data.".into(),
                });
            } else if trimmed.is_empty() && !v.is_empty() {
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!("{} holds only spaces", c.name),
                    detail: "It looks filled in, but there is nothing in it.".into(),
                });
            } else if trimmed.len() != v.len() {
                out.push(Finding {
                    level: Level::Info,
                    column: col.clone(),
                    title: format!("{} starts or ends with spaces", c.name),
                    detail: "Searches and comparisons that do not trim will miss it.".into(),
                });
            }
            if v.chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
                || v.contains('\u{200B}')
                || v.contains('\u{FEFF}')
            {
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!("{} contains invisible characters", c.name),
                    detail: "Usually pasted in by accident. They break comparisons and exports."
                        .into(),
                });
            }
        }

        // Dates in the future (for times that record when something happened).
        if is_time_type(&c.data_type) {
            let n = snake(&c.name);
            let future_ok = [
                "expire",
                "due",
                "scheduled",
                "valid_until",
                "ends",
                "end_",
                "until",
                "next_",
                "deadline",
                "start",
            ]
            .iter()
            .any(|k| n.contains(k));
            if let Some(us) = parse_time(&c.data_type, &v)
                && !future_ok
                && us > now_us + 86_400_000_000
            {
                out.push(Finding {
                    level: Level::Bad,
                    column: col.clone(),
                    title: format!("{} is in the future ({})", c.name, day(us)),
                    detail: "Something that already happened cannot have a future date. Often a time-zone or unit mistake.".into(),
                });
            }
            if let Some(us) = parse_time(&c.data_type, &v)
                && us < 0
                && us > i64::MIN / 2
            {
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!("{} is before 1970 ({})", c.name, day(us)),
                    detail: "Often a default or a zero that was turned into a date.".into(),
                });
            }
        }

        let Some(st) = st.filter(|_| big_enough) else {
            continue;
        };
        // Common values: is this one of them, or a rare one?
        let mcv_total: f64 = st.mcf.iter().sum();
        let pos = st.mcv.iter().position(|m| m == &v);
        let few_choices = st.n_distinct > 0.0 && st.n_distinct <= 50.0;
        match pos {
            Some(i) => {
                let f = st.mcf.get(i).copied().unwrap_or(0.0);
                if few_choices && f < 0.001 {
                    out.push(Finding {
                        level: Level::Info,
                        column: col.clone(),
                        title: format!("{} = “{}” is rare", c.name, shown(&v)),
                        detail: format!("Only {} of rows use this value.", pct(f)),
                    });
                }
            }
            None if few_choices && mcv_total >= 0.95 => {
                let usual: Vec<String> = st
                    .mcv
                    .iter()
                    .take(4)
                    .map(|m| format!("“{}”", shown(m)))
                    .collect();
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!(
                        "{} = “{}” is not one of the usual values",
                        c.name,
                        shown(&v)
                    ),
                    detail: format!(
                        "{} of rows use one of {} values{}{}.",
                        pct(mcv_total),
                        st.mcv.len(),
                        if sensitive_name(&c.name) {
                            ""
                        } else {
                            ", such as "
                        },
                        if sensitive_name(&c.name) {
                            String::new()
                        } else {
                            usual.join(", ")
                        }
                    ),
                });
            }
            _ => {}
        }
        // Range: outside nearly all rows (histogram ends), when not a common value.
        if pos.is_none() && st.histogram.len() >= 2 {
            let (lo, hi) = (&st.histogram[0], &st.histogram[st.histogram.len() - 1]);
            let outside = if is_number_type(&c.data_type) {
                match (v.parse::<f64>(), lo.parse::<f64>(), hi.parse::<f64>()) {
                    (Ok(x), Ok(a), Ok(b)) => (x < a || x > b)
                        .then_some((x < a, a, b))
                        .map(|(below, a, b)| (below, a.to_string(), b.to_string())),
                    _ => None,
                }
            } else if is_time_type(&c.data_type) {
                match (
                    parse_time(&c.data_type, &v),
                    parse_time(&c.data_type, lo),
                    parse_time(&c.data_type, hi),
                ) {
                    (Some(x), Some(a), Some(b)) => {
                        (x < a || x > b).then(|| (x < a, day(a), day(b)))
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some((below, a, b)) = outside {
                out.push(Finding {
                    level: Level::Warn,
                    column: col.clone(),
                    title: format!(
                        "{} is {} nearly every other row",
                        c.name,
                        if below { "lower than" } else { "higher than" }
                    ),
                    detail: if sensitive_name(&c.name) {
                        "Outside the range PostgreSQL has seen for this column.".into()
                    } else {
                        format!(
                            "{} is “{}”; almost all rows are between {a} and {b}.",
                            c.name,
                            shown(&v)
                        )
                    },
                });
            }
        }
    }

    // Updated before it was created.
    let find = |names: &[&str]| -> Option<(&Column, i64)> {
        t.columns.iter().find_map(|c| {
            let n = snake(&c.name);
            if names.contains(&n.as_str()) && is_time_type(&c.data_type) {
                values
                    .get(&c.name)
                    .cloned()
                    .flatten()
                    .and_then(|v| parse_time(&c.data_type, &v))
                    .map(|us| (c, us))
            } else {
                None
            }
        })
    };
    if let (Some((cc, c_us)), Some((uc, u_us))) = (
        find(&[
            "created_at",
            "created",
            "inserted_at",
            "created_on",
            "date_created",
            "creation_date",
        ]),
        find(&[
            "updated_at",
            "updated",
            "modified_at",
            "modified",
            "last_modified",
            "updated_on",
        ]),
    ) && u_us + 1_000_000 < c_us
    {
        out.push(Finding {
            level: Level::Bad,
            column: Some(uc.name.clone()),
            title: format!("{} is earlier than {}", uc.name, cc.name),
            detail: format!(
                "The row says it was last changed on {} but created on {}. One of the two is wrong.",
                day(u_us),
                day(c_us)
            ),
        });
    }
    out.sort_by_key(|f| f.level);
    out
}

fn stats_from_rows(rows: &[strata_pg_connector::PgRow]) -> HashMap<String, ColStats> {
    let mut out = HashMap::new();
    for r in rows {
        let Ok(Some(name)) = r.try_get::<Option<String>, _>(0) else {
            continue;
        };
        let arr = |i: usize| {
            r.try_get::<Option<String>, _>(i)
                .ok()
                .flatten()
                .map(|s| parse_array_literal(&s))
                .unwrap_or_default()
        };
        out.insert(
            name,
            ColStats {
                null_frac: r.try_get::<Option<f64>, _>(1).ok().flatten().unwrap_or(0.0),
                n_distinct: r.try_get::<Option<f64>, _>(2).ok().flatten().unwrap_or(0.0),
                mcv: arr(3),
                mcf: arr(4).iter().filter_map(|x| x.parse().ok()).collect(),
                histogram: arr(5),
            },
        );
    }
    out
}

/// Other rows (up to 20) whose value equals `$1` ignoring case and outer spaces;
/// this row's key is bound as `$2…`.
pub fn dup_sql(t: &Table, c: &Column, pk_cols: &[&Column]) -> String {
    let not_me: Vec<String> = pk_cols
        .iter()
        .enumerate()
        .map(|(i, k)| sql::eq(k, i + 2))
        .collect();
    format!(
        "SELECT count(*)::bigint FROM (SELECT 1 FROM {} WHERE lower(btrim({}::text)) = lower(btrim($1)) AND NOT ({}) LIMIT 20) AS d",
        sql::rel(&t.schema, &t.name),
        sql::ident(&c.name),
        not_me.join(" AND ")
    )
}

/// Case-insensitive duplicates of this row's value in unique-looking text
/// columns, when an index on `lower(col)` or the column makes it cheap.
/// The row being checked.
struct RowCtx<'a> {
    t: &'a Table,
    pk_cols: &'a [&'a Column],
    pk: &'a [String],
    values: &'a HashMap<String, Option<String>>,
    stats: &'a HashMap<String, ColStats>,
}

async fn duplicate_checks(
    pool: &ReadOnlyPool,
    row: &RowCtx<'_>,
    queries: &mut u32,
    notes: &mut Vec<String>,
) -> Vec<Finding> {
    let RowCtx {
        t,
        pk_cols,
        pk,
        values,
        stats,
    } = *row;
    let mut out = Vec::new();
    let candidates: Vec<&Column> = t
        .columns
        .iter()
        .filter(|c| is_text_type(&c.data_type) && !t.primary_key.contains(&c.name))
        .filter(|c| {
            let unique_index = t
                .indexes
                .iter()
                .any(|i| i.unique && i.key_columns.as_slice() == [c.name.clone()]);
            let mostly_unique = stats.get(&c.name).is_some_and(|s| s.n_distinct < -0.9);
            let n = snake(&c.name);
            unique_index
                || mostly_unique
                || n.contains("email")
                || n == "username"
                || n.ends_with("_code")
        })
        .take(4)
        .collect();
    let policy = CostPolicy {
        max_total_cost: 20_000.0,
        ..CostPolicy::default()
    };
    for c in candidates {
        let Some(Some(v)) = values.get(&c.name) else {
            continue;
        };
        if v.trim().is_empty() {
            continue;
        }
        let Ok(mut gq) = GuardedQuery::new("seance.checkup.dupes", dup_sql(t, c, pk_cols)) else {
            continue;
        };
        gq = gq.bind(Bind::Text(v.clone()));
        for p in pk {
            gq = gq.bind(Bind::Text(p.clone()));
        }
        let Ok(mut tx) = pool.begin().await else {
            continue;
        };
        *queries += 2;
        match fetch_all_checked(&mut tx, &gq, &policy).await {
            Ok(rows) => {
                let n: i64 = rows.first().and_then(|r| r.try_get(0).ok()).unwrap_or(0);
                if n > 0 {
                    out.push(Finding {
                        level: Level::Warn,
                        column: Some(c.name.clone()),
                        title: format!(
                            "{} other row{} have the same {} (ignoring case and spaces)",
                            if n >= 20 { "20 or more".to_owned() } else { n.to_string() },
                            if n == 1 { "" } else { "s" },
                            c.name
                        ),
                        detail: "Possibly the same person or thing saved twice, for example once as Jane@X.com and once as jane@x.com.".into(),
                    });
                }
            }
            Err(_) => notes.push(format!(
                "Duplicates in {} were not checked: it would need a full scan of the table.",
                c.name
            )),
        }
        let _ = tx.finish().await;
    }
    out
}

/// Run the health check for one row.
pub async fn checkup(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    table: &str,
    pk: &[String],
) -> Result<CheckUp, SeanceError> {
    let t = snap
        .tables
        .iter()
        .find(|x| x.qualified_name() == table)
        .ok_or_else(|| SeanceError::Invalid(format!("table {table} not found")))?;
    let pk_cols: Vec<&Column> = t
        .primary_key
        .iter()
        .filter_map(|k| sql::col(t, k))
        .collect();
    if pk_cols.is_empty() || pk_cols.len() != pk.len() {
        return Err(SeanceError::Invalid("primary key does not match".into()));
    }
    let mut queries = 0;
    let mut notes = Vec::new();

    let mut q = GuardedQuery::new("seance.checkup.row", sql::fetch_row(t, &pk_cols))?;
    for v in pk {
        q = q.bind(Bind::Text(v.clone()));
    }
    let mut tx = pool.begin().await?;
    let rows = tx.fetch_all(&q).await?;
    let st_rows = tx
        .fetch_all(
            &GuardedQuery::new("seance.checkup.stats", STATS_SQL)?
                .bind(Bind::Text(t.schema.clone()))
                .bind(Bind::Text(t.name.clone())),
        )
        .await?;
    tx.finish().await?;
    queries += 2;
    let Some(r) = rows.first() else {
        return Ok(CheckUp {
            found: false,
            findings: Vec::new(),
            columns_checked: 0,
            columns_with_stats: 0,
            notes,
            queries,
        });
    };
    let values: HashMap<String, Option<String>> = t
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (
                c.name.clone(),
                r.try_get::<Option<String>, _>(i + 2).ok().flatten(),
            )
        })
        .collect();
    let stats = stats_from_rows(&st_rows);
    if stats.is_empty() {
        notes.push(
            "PostgreSQL has no statistics for this table yet (it has not been ANALYZEd), so the row could not be compared with the others."
                .into(),
        );
    }
    let now_us = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    let mut findings = check_values(t, &values, &stats, now_us);
    findings.extend(
        duplicate_checks(
            pool,
            &RowCtx {
                t,
                pk_cols: &pk_cols,
                pk,
                values: &values,
                stats: &stats,
            },
            &mut queries,
            &mut notes,
        )
        .await,
    );
    findings.sort_by_key(|f| f.level);
    Ok(CheckUp {
        found: true,
        findings,
        columns_checked: t.columns.len(),
        columns_with_stats: stats.len(),
        notes,
        queries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use strata_profiler::schema::Column;

    fn col(name: &str, ty: &str) -> Column {
        Column {
            name: name.into(),
            position: 0,
            data_type: ty.into(),
            not_null: false,
            default_expr: None,
            identity: None,
            generated: None,
        }
    }

    fn table() -> Table {
        Table {
            oid: 1,
            schema: "shop".into(),
            name: "orders".into(),
            kind: "r".into(),
            is_partition: false,
            row_estimate: 10_000.0,
            estimated_bytes: 0,
            frozen_xid_age: None,
            last_analyze: None,
            columns: vec![
                col("id", "bigint"),
                col("status", "text"),
                col("note", "text"),
                col("amount", "numeric(12,2)"),
                col("created_at", "timestamp with time zone"),
                col("updated_at", "timestamp with time zone"),
                col("expires_at", "timestamp with time zone"),
                col("coupon", "text"),
            ],
            primary_key: vec!["id".into()],
            foreign_keys: vec![],
            indexes: vec![],
        }
    }

    fn vals(pairs: &[(&str, Option<&str>)]) -> HashMap<String, Option<String>> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
            .collect()
    }

    const NOW: i64 = 1_767_225_600_000_000; // 2026-01-01

    #[test]
    fn finds_what_a_person_would_flag() {
        let mut stats = HashMap::new();
        stats.insert(
            "status".to_owned(),
            ColStats {
                null_frac: 0.0,
                n_distinct: 3.0,
                mcv: vec!["paid".into(), "pending".into(), "refunded".into()],
                mcf: vec![0.7, 0.25, 0.05],
                histogram: vec![],
            },
        );
        stats.insert(
            "amount".to_owned(),
            ColStats {
                null_frac: 0.0,
                n_distinct: -0.5,
                mcv: vec![],
                mcf: vec![],
                histogram: vec!["1.00".into(), "50.00".into(), "999.00".into()],
            },
        );
        stats.insert(
            "coupon".to_owned(),
            ColStats {
                null_frac: 0.999,
                ..ColStats::default()
            },
        );
        stats.insert(
            "note".to_owned(),
            ColStats {
                null_frac: 0.001,
                ..ColStats::default()
            },
        );
        let v = vals(&[
            ("id", Some("1")),
            ("status", Some("PAID ")),
            ("note", None),
            ("amount", Some("250000.00")),
            ("created_at", Some("2025-06-01 10:00:00+00")),
            ("updated_at", Some("2025-05-01 10:00:00+00")),
            ("expires_at", Some("2027-01-01 00:00:00+00")),
            ("coupon", Some("null")),
        ]);
        let f = check_values(&table(), &v, &stats, NOW);
        let titles: Vec<&str> = f.iter().map(|x| x.title.as_str()).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.contains("status") && t.contains("not one of the usual")),
            "{titles:?}"
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("status starts or ends with spaces"))
        );
        assert!(titles.iter().any(|t| t.contains("note is empty")));
        assert!(titles.iter().any(|t| t.contains("amount is higher than")));
        assert!(
            titles
                .iter()
                .any(|t| t.contains("updated_at is earlier than created_at"))
        );
        assert!(
            titles
                .iter()
                .any(|t| t.contains("coupon holds the placeholder"))
        );
        assert!(titles.iter().any(|t| t.contains("coupon is filled in")));
        // expires_at may be in the future.
        assert!(!titles.iter().any(|t| t.contains("expires_at")));
        // Worst first.
        assert_eq!(f.first().map(|x| x.level), Some(Level::Bad));
    }

    #[test]
    fn future_dates_and_clean_rows() {
        let v = vals(&[
            ("id", Some("1")),
            ("created_at", Some("2031-01-01 00:00:00+00")),
        ]);
        let f = check_values(&table(), &v, &HashMap::new(), NOW);
        assert!(
            f.iter()
                .any(|x| x.level == Level::Bad && x.title.contains("in the future"))
        );
        let ok = vals(&[
            ("id", Some("1")),
            ("status", Some("paid")),
            ("created_at", Some("2025-01-01 00:00:00+00")),
        ]);
        assert!(check_values(&table(), &ok, &HashMap::new(), NOW).is_empty());
    }

    #[test]
    fn statements_pass_the_guard() {
        GuardedQuery::new("t", STATS_SQL).expect("stats query is read-only");
        let t = table();
        let pk: Vec<&Column> = t.columns.iter().take(1).collect();
        GuardedQuery::new("t", dup_sql(&t, &t.columns[1], &pk)).expect("dup query is read-only");
        for c in &t.columns {
            GuardedQuery::new("t", crate::find::lookup_sql(&t, c)).expect("lookup is read-only");
        }
    }
}
