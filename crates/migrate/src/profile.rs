//! Exact counts per category for one location (a full read-only scan), and
//! on-screen samples per category. Samples are returned to the caller only;
//! nothing here stores values.

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};

use crate::email::{Category, LowerMode, sql_laterals};
use crate::{Location, MigrateError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub location: Location,
    pub total: i64,
    /// Category name → rows.
    pub counts: BTreeMap<String, i64>,
    pub elapsed_ms: u64,
}

impl Profile {
    pub fn count(&self, c: Category) -> i64 {
        self.counts.get(c.as_str()).copied().unwrap_or(0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub raw: String,
    pub cleaned: String,
}

pub fn profile_sql(loc: &Location, mode: LowerMode) -> String {
    format!(
        "SELECT k.cat, count(*)::bigint FROM {} AS src{} GROUP BY k.cat",
        loc.table_sql(),
        sql_laterals(&loc.expr("src"), "", mode)
    )
}

pub fn samples_sql(loc: &Location, mode: LowerMode) -> String {
    format!(
        "SELECT r.x, n.n FROM {} AS src{} WHERE k.cat = $1 LIMIT 8",
        loc.table_sql(),
        sql_laterals(&loc.expr("src"), "", mode)
    )
}

pub async fn profile(
    pool: &ReadOnlyPool,
    loc: &Location,
    mode: LowerMode,
) -> Result<Profile, MigrateError> {
    let started = Instant::now();
    let q = GuardedQuery::new("migrate.profile", profile_sql(loc, mode))?;
    let mut tx = pool.begin().await?;
    let rows = tx.fetch_all(&q).await?;
    tx.finish().await?;
    let mut counts = BTreeMap::new();
    let mut total = 0;
    for r in rows {
        let cat: String = r
            .try_get(0)
            .map_err(|e| MigrateError::Invalid(e.to_string()))?;
        let n: i64 = r
            .try_get(1)
            .map_err(|e| MigrateError::Invalid(e.to_string()))?;
        total += n;
        counts.insert(cat, n);
    }
    Ok(Profile {
        location: loc.clone(),
        total,
        counts,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub async fn samples(
    pool: &ReadOnlyPool,
    loc: &Location,
    mode: LowerMode,
    cat: Category,
) -> Result<Vec<Sample>, MigrateError> {
    let q = GuardedQuery::new("migrate.samples", samples_sql(loc, mode))?
        .bind(Bind::Text(cat.as_str().into()));
    let mut tx = pool.begin().await?;
    let rows = tx.fetch_all(&q).await?;
    tx.finish().await?;
    Ok(rows
        .iter()
        .map(|r| Sample {
            raw: r
                .try_get::<Option<String>, _>(0)
                .ok()
                .flatten()
                .unwrap_or_default(),
            cleaned: r
                .try_get::<Option<String>, _>(1)
                .ok()
                .flatten()
                .unwrap_or_default(),
        })
        .collect())
}
