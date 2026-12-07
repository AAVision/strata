//! Proves, on the connected server, that the SQL rules and the Rust rules give
//! the same answer for every input in [`CORPUS`], in both lowercase modes.
//! Read-only: the inputs are bound as a parameter, no table is touched.

use serde::{Deserialize, Serialize};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};

use crate::MigrateError;
use crate::email::{CORPUS, LowerMode, classify, normalize, sql_laterals};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mismatch {
    pub input: String,
    pub mode: LowerMode,
    pub expected_category: String,
    pub server_category: String,
    pub expected_cleaned: String,
    pub server_cleaned: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfCheck {
    pub checked: usize,
    pub agreed: usize,
    pub mismatches: Vec<Mismatch>,
    pub server_version: String,
}

pub fn check_sql(mode: LowerMode) -> String {
    format!(
        "SELECT v.i::bigint, k.cat, n.n FROM unnest($1::text[]) WITH ORDINALITY AS v(x, i){} ORDER BY v.i",
        sql_laterals("v.x", "", mode)
    )
}

/// The generic match keys ([`crate::rules`]) of each input.
pub fn keys_sql() -> String {
    format!(
        "SELECT v.i::bigint, {}, {}, {} FROM unnest($1::text[]) WITH ORDINALITY AS v(x, i) ORDER BY v.i",
        crate::rules::sql_key_spaces("(v.x COLLATE \"C\")"),
        crate::rules::sql_key_case("(v.x COLLATE \"C\")"),
        crate::rules::sql_key_format("(v.x COLLATE \"C\")"),
    )
}

pub async fn run(pool: &ReadOnlyPool) -> Result<SelfCheck, MigrateError> {
    let inputs: Vec<String> = CORPUS.iter().map(|s| (*s).to_owned()).collect();
    let mut tx = pool.begin().await?;
    let ver: String = tx
        .fetch_one(&GuardedQuery::new(
            "migrate.selfcheck.version",
            "SELECT current_setting('server_version')",
        )?)
        .await?
        .try_get(0)
        .unwrap_or_default();
    let mut out = SelfCheck {
        checked: 0,
        agreed: 0,
        mismatches: Vec::new(),
        server_version: ver,
    };
    for mode in [LowerMode::Whole, LowerMode::DomainOnly] {
        let q = GuardedQuery::new("migrate.selfcheck", check_sql(mode))?
            .bind(Bind::TextArray(inputs.clone()));
        let rows = tx.fetch_all(&q).await?;
        for r in rows {
            let i: i64 = r
                .try_get(0)
                .map_err(|e| MigrateError::Invalid(e.to_string()))?;
            let cat: String = r
                .try_get(1)
                .map_err(|e| MigrateError::Invalid(e.to_string()))?;
            let n: Option<String> = r.try_get(2).ok().flatten();
            let Some(input) = usize::try_from(i - 1).ok().and_then(|i| inputs.get(i)) else {
                continue;
            };
            let want_cat = classify(Some(input), mode).as_str().to_owned();
            let want_n = normalize(input, mode);
            out.checked += 1;
            let got_n = n.unwrap_or_default();
            if want_cat == cat && want_n == got_n {
                out.agreed += 1;
            } else {
                out.mismatches.push(Mismatch {
                    input: input.clone(),
                    mode,
                    expected_category: want_cat,
                    server_category: cat,
                    expected_cleaned: want_n,
                    server_cleaned: got_n,
                });
            }
        }
    }
    // Generic match keys (column spider and generic plan).
    let kin: Vec<String> = crate::rules::CORPUS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let q =
        GuardedQuery::new("migrate.selfcheck.keys", keys_sql())?.bind(Bind::TextArray(kin.clone()));
    for r in tx.fetch_all(&q).await? {
        let i: i64 = r
            .try_get(0)
            .map_err(|e| MigrateError::Invalid(e.to_string()))?;
        let Some(input) = usize::try_from(i - 1).ok().and_then(|i| kin.get(i)) else {
            continue;
        };
        let got: Vec<String> = (1..4)
            .map(|j| {
                r.try_get::<Option<String>, _>(j)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            })
            .collect();
        let want = [
            crate::rules::key_spaces(input),
            crate::rules::key_case(input),
            crate::rules::key_format(input),
        ];
        for (k, name) in ["spaces", "case", "format"].iter().enumerate() {
            out.checked += 1;
            if got[k] == want[k] {
                out.agreed += 1;
            } else {
                out.mismatches.push(Mismatch {
                    input: input.clone(),
                    mode: LowerMode::Whole,
                    expected_category: format!("key {name}"),
                    server_category: format!("key {name}"),
                    expected_cleaned: want[k].clone(),
                    server_cleaned: got[k].clone(),
                });
            }
        }
    }
    tx.finish().await?;
    Ok(out)
}
