//! Find every place emails are stored. Three read-only signals:
//! - **Name**: column names like `email`, `contactEmail`, `e_mail`, `user_mail`.
//! - **Values**: up to [`SAMPLE_ROWS`] rows per table; the share of non-null
//!   text values that contain an address.
//! - **JSON**: up to [`JSON_ROWS`] documents per json/jsonb column, walked in
//!   memory; object key paths whose string values are addresses.
//!
//! Sampled values are only counted, never kept.

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::Regex;
use serde::{Deserialize, Serialize};
use strata_evidence_sources::ids::snake;
use strata_pg_connector::{GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::{CatalogSnapshot, Table};

use crate::{Location, MigrateError, ident, is_json_type, is_text_type};

/// Rows read per table for the value signal.
pub const SAMPLE_ROWS: u32 = 500;
/// Documents read per JSON column.
pub const JSON_ROWS: u32 = 200;
/// Columns per sampling query.
const COLS_PER_QUERY: usize = 40;
/// Share of sampled values that must contain an address.
pub const MIN_SHARE: f64 = 0.3;
/// Share above which a found place is pre-selected.
pub const SUGGEST_SHARE: f64 = 0.5;
const MAX_JSON_DEPTH: usize = 6;

/// Loose "contains an address" pattern for the value signal (unanchored, so
/// `Jane <jane@x.com>` counts). The strict rules live in [`crate::email`].
pub const LOOSE: &str = r"[A-Za-z0-9._%+'-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}";
#[allow(clippy::expect_used)]
static RE_LOOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(LOOSE).expect("static pattern"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundBy {
    Name,
    Values,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub location: Location,
    pub found_by: Vec<FoundBy>,
    /// Non-null values looked at.
    pub sampled: u64,
    /// Of those, values containing an address.
    pub looks_like: u64,
    pub row_estimate: f64,
    /// Pre-selected in the UI.
    pub suggested: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub tables_scanned: usize,
    pub columns_checked: usize,
    pub sample_rows: u32,
    /// Tables that could not be read, and other things worth knowing.
    pub notes: Vec<String>,
}

/// Name suffixes that describe something about an email rather than the address.
const NOT_ADDRESS: &[&str] = &[
    "verified",
    "confirmed",
    "confirmation",
    "sent",
    "count",
    "status",
    "token",
    "hash",
    "template",
    "domain",
    "type",
    "enabled",
    "notifications",
    "frequency",
    "bounced",
    "provider",
    "subject",
    "body",
    "opt",
    "in",
    "id",
];

/// Does a column name say "email address"? Returns (matches, looks like a
/// property of an email rather than the address).
pub fn name_signal(column: &str) -> (bool, bool) {
    let s = snake(column);
    let tokens: Vec<&str> = s.split('_').filter(|t| !t.is_empty()).collect();
    let hit = s.contains("email")
        || s.contains("e_mail")
        || tokens.contains(&"mail")
        || tokens.contains(&"mailaddress");
    let last = tokens.last().copied().unwrap_or("");
    let property = hit && NOT_ADDRESS.contains(&last) && last != "email";
    (hit, property)
}

fn share(looks: u64, sampled: u64) -> f64 {
    if sampled == 0 {
        0.0
    } else {
        looks as f64 / sampled as f64
    }
}

fn scannable(t: &Table) -> bool {
    (t.kind == "r" || t.kind == "p") && !t.is_partition
}

#[derive(Default)]
struct JsonStats {
    /// path → (string values, addresses)
    paths: BTreeMap<Vec<String>, (u64, u64)>,
    in_arrays: BTreeMap<String, u64>,
}

fn walk(v: &serde_json::Value, path: &mut Vec<String>, in_array: bool, st: &mut JsonStats) {
    if path.len() > MAX_JSON_DEPTH {
        return;
    }
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                path.push(k.clone());
                walk(x, path, in_array, st);
                path.pop();
            }
        }
        serde_json::Value::Array(a) => {
            for x in a {
                walk(x, path, true, st);
            }
        }
        serde_json::Value::String(s) => {
            let looks = RE_LOOSE.is_match(s);
            if in_array {
                if looks {
                    *st.in_arrays.entry(path.join(".")).or_default() += 1;
                }
            } else if !path.is_empty() {
                let e = st.paths.entry(path.clone()).or_default();
                e.0 += 1;
                e.1 += u64::from(looks);
            }
        }
        _ => {}
    }
}

/// Key paths in sampled JSON documents whose values are addresses.
/// A JSON key path with (string values seen, addresses among them).
pub type PathStats = (Vec<String>, u64, u64);

pub fn json_paths(docs: &[String]) -> (Vec<PathStats>, Vec<String>) {
    let mut st = JsonStats::default();
    for d in docs {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(d) {
            walk(&v, &mut Vec::new(), false, &mut st);
        }
    }
    let found = st
        .paths
        .into_iter()
        .filter(|(_, (n, m))| *m >= 3 && share(*m, *n) >= MIN_SHARE)
        .map(|(p, (n, m))| (p, n, m))
        .collect();
    let arrays = st
        .in_arrays
        .into_iter()
        .filter(|(_, m)| *m >= 3)
        .map(|(p, m)| format!("{p}[] ({m} addresses inside arrays)"))
        .collect();
    (found, arrays)
}

/// The value-signal query for a batch of text columns of one table.
pub fn sample_sql(t: &Table, cols: &[&str]) -> String {
    let mut sel = Vec::new();
    for (i, c) in cols.iter().enumerate() {
        let q = format!("s.{}", ident(c));
        sel.push(format!("count({q})::bigint AS n{i}"));
        sel.push(format!(
            "count(*) FILTER (WHERE {q}::text ~ {})::bigint AS m{i}",
            crate::email::lit(LOOSE)
        ));
    }
    let inner: Vec<String> = cols.iter().map(|c| ident(c)).collect();
    format!(
        "SELECT {} FROM (SELECT {} FROM {}.{} LIMIT {SAMPLE_ROWS}) AS s",
        sel.join(", "),
        inner.join(", "),
        ident(&t.schema),
        ident(&t.name)
    )
}

pub fn json_sql(t: &Table, col: &str) -> String {
    format!(
        "SELECT s.v::text FROM (SELECT {c} AS v FROM {}.{} WHERE {c} IS NOT NULL LIMIT {JSON_ROWS}) AS s",
        ident(&t.schema),
        ident(&t.name),
        c = ident(col)
    )
}

fn loc(t: &Table, column: &str, path: Vec<String>, data_type: &str) -> Location {
    Location {
        schema: t.schema.clone(),
        table: t.name.clone(),
        column: column.to_owned(),
        json_path: path,
        data_type: data_type.to_owned(),
    }
}

async fn scan_table(
    pool: &ReadOnlyPool,
    t: &Table,
    out: &mut Vec<Candidate>,
    notes: &mut Vec<String>,
) -> Result<usize, MigrateError> {
    let text: Vec<&str> = t
        .columns
        .iter()
        .filter(|c| is_text_type(&c.data_type))
        .map(|c| c.name.as_str())
        .collect();
    let mut checked = 0;
    let mut tx = pool.begin().await?;
    for chunk in text.chunks(COLS_PER_QUERY) {
        let q = GuardedQuery::new("migrate.discover.values", sample_sql(t, chunk))?;
        let row = tx.fetch_one(&q).await?;
        for (i, c) in chunk.iter().enumerate() {
            checked += 1;
            let n: i64 = row.try_get(2 * i).unwrap_or(0);
            let m: i64 = row.try_get(2 * i + 1).unwrap_or(0);
            let (n, m) = (n.max(0) as u64, m.max(0) as u64);
            let (named, property) = name_signal(c);
            let by_values = m >= 3 && share(m, n) >= MIN_SHARE;
            if !named && !by_values {
                continue;
            }
            let mut found_by = Vec::new();
            if named {
                found_by.push(FoundBy::Name);
            }
            if by_values {
                found_by.push(FoundBy::Values);
            }
            let s = share(m, n);
            let suggested = (s >= SUGGEST_SHARE && !property) || (named && !property && n == 0);
            let note = if named && n > 0 && s < MIN_SHARE {
                Some("named like an email, but few sampled values are addresses".into())
            } else if property {
                Some("looks like a property of an email, not the address".into())
            } else if n == 0 {
                Some("no values in the sampled rows".into())
            } else {
                None
            };
            let dt = t
                .columns
                .iter()
                .find(|x| x.name == *c)
                .map(|x| x.data_type.clone())
                .unwrap_or_default();
            out.push(Candidate {
                location: loc(t, c, Vec::new(), &dt),
                found_by,
                sampled: n,
                looks_like: m,
                row_estimate: t.row_estimate,
                suggested,
                note,
            });
        }
    }
    for c in t.columns.iter().filter(|c| is_json_type(&c.data_type)) {
        checked += 1;
        let q = GuardedQuery::new("migrate.discover.json", json_sql(t, &c.name))?;
        let docs: Vec<String> = tx
            .fetch_all(&q)
            .await?
            .iter()
            .filter_map(|r| r.try_get::<String, _>(0).ok())
            .collect();
        let (paths, arrays) = json_paths(&docs);
        for (p, n, m) in paths {
            let named = p.last().is_some_and(|k| name_signal(k).0);
            let mut found_by = vec![FoundBy::Json];
            if named {
                found_by.push(FoundBy::Name);
            }
            out.push(Candidate {
                location: loc(t, &c.name, p, &c.data_type),
                found_by,
                sampled: n,
                looks_like: m,
                row_estimate: t.row_estimate,
                suggested: share(m, n) >= SUGGEST_SHARE,
                note: None,
            });
        }
        for a in arrays {
            notes.push(format!(
                "{}.{}.{}: {a}. Addresses inside JSON arrays are not supported yet.",
                t.schema, t.name, c.name
            ));
        }
    }
    tx.finish().await?;
    Ok(checked)
}

/// Discover email locations in every ordinary table of the snapshot.
pub async fn discover(
    pool: &ReadOnlyPool,
    snap: &CatalogSnapshot,
    cancel: Option<&AtomicBool>,
    on_progress: &(dyn Fn(usize, usize, &str) + Send + Sync),
) -> Result<Discovery, MigrateError> {
    let tables: Vec<&Table> = snap.tables.iter().filter(|t| scannable(t)).collect();
    let total = tables.len();
    let mut candidates = Vec::new();
    let mut notes = Vec::new();
    let mut checked = 0;
    for (i, t) in tables.iter().enumerate() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(MigrateError::Cancelled);
        }
        on_progress(i, total, &t.qualified_name());
        match scan_table(pool, t, &mut candidates, &mut notes).await {
            Ok(n) => checked += n,
            Err(MigrateError::Guard(g)) => return Err(MigrateError::Guard(g)),
            Err(e) => notes.push(format!("{}: could not be read ({e})", t.qualified_name())),
        }
    }
    on_progress(total, total, "");
    candidates.sort_by(|a, b| {
        b.suggested
            .cmp(&a.suggested)
            .then(b.looks_like.cmp(&a.looks_like))
            .then(a.location.id().cmp(&b.location.id()))
    });
    Ok(Discovery {
        candidates,
        tables_scanned: total,
        columns_checked: checked,
        sample_rows: SAMPLE_ROWS,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for n in [
            "email",
            "Email",
            "contactEmail",
            "billing_email",
            "e_mail",
            "user_mail",
            "EmailAddress",
            "email_address",
            "mail",
        ] {
            assert!(name_signal(n).0, "{n}");
        }
        for n in [
            "mailbox_size",
            "gmail_token_x",
            "name",
            "female",
            "emails_sent_total",
        ] {
            // `emails_sent_total` still mentions email; it is a property, not an address.
            let (hit, _) = name_signal(n);
            assert_eq!(hit, n == "emails_sent_total", "{n}");
        }
        assert!(name_signal("email_verified").1);
        assert!(name_signal("email_status").1);
        assert!(!name_signal("backup_email").1);
    }

    #[test]
    fn json_walk() {
        let docs: Vec<String> = (0..5)
            .map(|i| {
                format!(
                    r#"{{"customer":{{"contact":{{"email":"u{i}@x.com"}},"name":"n"}},"cc":["a{i}@x.com"],"note":"hi"}}"#
                )
            })
            .collect();
        let (paths, arrays) = json_paths(&docs);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].0, vec!["customer", "contact", "email"]);
        assert_eq!((paths[0].1, paths[0].2), (5, 5));
        assert_eq!(arrays.len(), 1);
    }
}
