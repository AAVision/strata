//! [`RowLookup`] against PostgreSQL: one guarded, read-only, index-backed
//! query per batch: `SELECT pk::text, created_us FROM t WHERE pk = ANY($1::text[]::type[])`.

use std::collections::HashMap;

use futures::future::BoxFuture;
use strata_eras::axis::{self, AxisKind};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::CatalogSnapshot;

use crate::{EntityMap, RowLookup};

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The lookup statement for one mapping (checked by the SQL guard in tests).
pub fn lookup_sql(
    schema: &str,
    table: &str,
    pk: &str,
    data_type: &str,
    axis_col: Option<&str>,
) -> String {
    let safe_type = data_type
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ','))
        && !data_type.is_empty();
    let (lhs, arr) = if safe_type {
        (ident(pk), format!("$1::text[]::{data_type}[]"))
    } else {
        (format!("{}::text", ident(pk)), "$1::text[]".into())
    };
    let created = axis_col.map_or("NULL::bigint".into(), |a| {
        format!("(date_part('epoch', {}) * 1000000)::bigint", ident(a))
    });
    format!(
        "SELECT {}::text AS k, {created} AS c FROM {}.{} WHERE {lhs} = ANY({arr})",
        ident(pk),
        ident(schema),
        ident(table)
    )
}

#[derive(Debug)]
pub struct PgLookup<'a> {
    pub pool: &'a ReadOnlyPool,
    pub snap: &'a CatalogSnapshot,
}

impl RowLookup for PgLookup<'_> {
    fn lookup<'a>(
        &'a mut self,
        map: &'a EntityMap,
        keys: &'a [String],
    ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>> {
        Box::pin(async move {
            let t = self
                .snap
                .tables
                .iter()
                .find(|t| t.qualified_name() == map.table)
                .ok_or("table not in snapshot")?;
            let ax = axis::choose(t, None, None)
                .ok()
                .filter(|a| a.kind == AxisKind::Timestamp);
            let sql = lookup_sql(
                &t.schema,
                &t.name,
                &map.column,
                &map.data_type,
                ax.as_ref().map(|a| a.column.as_str()),
            );
            let q = GuardedQuery::new("correlate.lookup", sql)
                .map_err(|e| e.to_string())?
                .bind(Bind::TextArray(keys.to_vec()));
            let mut tx = self.pool.begin().await.map_err(|e| e.to_string())?;
            let rows = tx.fetch_all(&q).await.map_err(|e| e.to_string())?;
            tx.finish().await.map_err(|e| e.to_string())?;
            Ok(rows
                .iter()
                .filter_map(|r| {
                    let k: String = r.try_get(0).ok()?;
                    let c: Option<i64> = r.try_get(1).ok().flatten();
                    Some((k, c))
                })
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_sql_passes_guard() {
        for (dt, ax) in [
            ("bigint", Some("created_at")),
            ("uuid", None),
            ("text", None),
            ("weird;type", None),
        ] {
            let sql = lookup_sql("shop", "orders", "id", dt, ax);
            GuardedQuery::new("t", sql.clone()).unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
    }
}
