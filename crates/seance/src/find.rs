//! Find rows by any value (an email, an order number, a UUID) without knowing
//! the table or the key. Read-only and cheap by construction: only columns
//! that lead an index are searched, the value is only compared where it fits
//! the column's type, and each lookup is checked with EXPLAIN first, so a
//! search never scans a whole table.

use serde::{Deserialize, Serialize};
use strata_pg_connector::explain::{CostPolicy, fetch_all_checked};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Column, Table};

use crate::{SeanceError, sql};

/// Most index lookups one search makes.
pub const MAX_LOOKUPS: usize = 400;
const PER_COLUMN: i64 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoundRow {
    pub table: String,
    pub column: String,
    /// Primary-key values, in key order.
    pub pk: Vec<String>,
    /// The column is the table's primary key.
    pub is_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindResult {
    pub rows: Vec<FoundRow>,
    pub columns_searched: usize,
    /// Columns not searched because the lookup would have scanned the table.
    pub skipped: usize,
    /// More columns could have been searched than one search allows.
    pub capped: bool,
}

/// Can `value` be compared with a column of this type?
pub fn fits(data_type: &str, value: &str) -> bool {
    let t = data_type.to_ascii_lowercase();
    let base = t.split('(').next().unwrap_or("").trim();
    let v = value.trim();
    match base {
        "smallint" | "integer" | "bigint" => v.parse::<i64>().is_ok(),
        "numeric" | "real" | "double precision" | "decimal" => {
            v.parse::<f64>().is_ok_and(f64::is_finite)
        }
        "uuid" => {
            let h: String = v.chars().filter(|c| *c != '-').collect();
            h.len() == 32 && h.chars().all(|c| c.is_ascii_hexdigit())
        }
        "text" | "citext" | "character varying" | "character" | "varchar" => {
            !v.is_empty() && v.chars().count() <= 500
        }
        _ => false,
    }
}

/// Searchable columns of a table: those that start an index, and fit the value.
pub fn columns<'a>(t: &'a Table, value: &str) -> Vec<&'a Column> {
    let mut out: Vec<&Column> = Vec::new();
    for i in t.indexes.iter().filter(|i| i.valid && !i.partial) {
        let Some(first) = i.key_columns.first() else {
            continue;
        };
        let Some(c) = sql::col(t, first) else {
            continue;
        };
        if fits(&c.data_type, value) && !out.iter().any(|x| x.name == c.name) {
            out.push(c);
        }
    }
    out
}

/// `SELECT pk::text… FROM t WHERE col = $1::type LIMIT $2`
pub fn lookup_sql(t: &Table, c: &Column) -> String {
    let pk: Vec<String> = t
        .primary_key
        .iter()
        .map(|k| format!("{}::text", sql::ident(k)))
        .collect();
    let cast = c
        .data_type
        .split('(')
        .next()
        .map(str::trim)
        .and_then(sql::cast_type)
        .unwrap_or("text");
    format!(
        "SELECT {} FROM {} WHERE {} = $1::{cast} LIMIT $2",
        pk.join(", "),
        sql::rel(&t.schema, &t.name),
        sql::ident(&c.name)
    )
}

pub async fn find(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    value: &str,
) -> Result<FindResult, SeanceError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(SeanceError::Invalid("type a value to search for".into()));
    }
    let mut work: Vec<(&Table, &Column)> = Vec::new();
    for t in snap.tables.iter().filter(|t| {
        !t.primary_key.is_empty() && !t.is_partition && (t.kind == "r" || t.kind == "p")
    }) {
        for c in columns(t, value) {
            work.push((t, c));
        }
    }
    // Primary keys first, then the rest: a key match is the strongest answer.
    work.sort_by_key(|(t, c)| !(t.primary_key.len() == 1 && t.primary_key[0] == c.name));
    let capped = work.len() > MAX_LOOKUPS;
    work.truncate(MAX_LOOKUPS);
    let policy = CostPolicy {
        max_total_cost: 5_000.0,
        ..CostPolicy::default()
    };
    let mut rows = Vec::new();
    let mut skipped = 0;
    let searched = work.len();
    for (t, c) in work {
        let q = GuardedQuery::new("seance.find", lookup_sql(t, c))?
            .bind(Bind::Text(value.to_owned()))
            .bind(PER_COLUMN);
        let mut tx = pool.begin().await?;
        match fetch_all_checked(&mut tx, &q, &policy).await {
            Ok(found) => {
                for r in found {
                    let pk: Vec<String> = (0..t.primary_key.len())
                        .map(|i| {
                            r.try_get::<Option<String>, _>(i)
                                .ok()
                                .flatten()
                                .unwrap_or_default()
                        })
                        .collect();
                    rows.push(FoundRow {
                        table: t.qualified_name(),
                        column: c.name.clone(),
                        is_key: t.primary_key.len() == 1 && t.primary_key[0] == c.name,
                        pk,
                    });
                }
            }
            Err(_) => skipped += 1,
        }
        let _ = tx.finish().await;
    }
    Ok(FindResult {
        rows,
        columns_searched: searched,
        skipped,
        capped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_fits_type() {
        assert!(fits("bigint", "1042"));
        assert!(!fits("bigint", "jane@x.com"));
        assert!(fits("uuid", "0190c3a2-7b1e-7c3d-9e4f-1a2b3c4d5e6f"));
        assert!(!fits("uuid", "1042"));
        assert!(fits("character varying(255)", "jane@x.com"));
        assert!(fits("numeric(12,2)", "19.99"));
        assert!(!fits("jsonb", "x"));
    }
}
