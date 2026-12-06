//! Catalog discovery. Four catalog queries in one short read-only transaction,
//! no per-table round trips, no locks on user tables (sizes come from
//! `relpages`, not `pg_total_relation_size`, which would take a lock).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use stratadb_core::{Claim, ClaimBuilder, ClaimKind, Evidence, Subject};
use stratadb_pg_connector::decode::{Decode, Postgres, Type};
use stratadb_pg_connector::{ConnectorError, GuardedQuery, PgRow, ReadOnlyPool, Row};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProfilerError {
    #[error(transparent)]
    Connector(#[from] ConnectorError),
    #[error("could not decode catalog row ({query}): {message}")]
    Decode {
        query: &'static str,
        message: String,
    },
    #[error("SQL guard rejected a discovery query: {0}")]
    Guard(#[from] stratadb_pg_connector::guard::GuardError),
    #[error("claim construction failed: {0}")]
    Claim(#[from] stratadb_core::CoreError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverOptions {
    /// Stop after this many tables (the result says if it was truncated).
    pub max_tables: i64,
}

impl Default for DiscoverOptions {
    fn default() -> Self {
        Self { max_tables: 10_000 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub position: i32,
    pub data_type: String,
    pub not_null: bool,
    pub default_expr: Option<String>,
    /// `a` (always) / `d` (by default) for identity columns.
    pub identity: Option<String>,
    /// `s` for stored generated columns.
    pub generated: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
    /// `false` for constraints added `NOT VALID` and never validated: orphans may exist.
    pub validated: bool,
    pub deferrable: bool,
    /// A valid index exists whose leading key columns are exactly the FK columns.
    pub has_supporting_index: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub name: String,
    /// Key columns in order; expression columns are `<expr>`.
    pub key_columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    pub valid: bool,
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub oid: i64,
    pub schema: String,
    pub name: String,
    /// `r` table, `p` partitioned table.
    pub kind: String,
    pub is_partition: bool,
    /// Planner estimate (`pg_class.reltuples`); -1 means never vacuumed/analyzed.
    pub row_estimate: f64,
    /// `relpages × block_size` as of the last VACUUM/ANALYZE.
    pub estimated_bytes: i64,
    /// `age(relfrozenxid)`; `None` for partitioned parents.
    pub frozen_xid_age: Option<i64>,
    pub last_analyze: Option<String>,
    pub columns: Vec<Column>,
    pub primary_key: Vec<String>,
    pub foreign_keys: Vec<ForeignKey>,
    pub indexes: Vec<Index>,
}

impl Table {
    pub fn qualified_name(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogSnapshot {
    pub database: String,
    pub server_version_num: i32,
    pub tables: Vec<Table>,
    /// True when `max_tables` stopped discovery early.
    pub truncated: bool,
    /// Hash of the structure only (names, types, keys, indexes), not of
    /// volatile statistics, so it changes only when the schema changes.
    pub catalog_hash: String,
}

const NS_FILTER: &str = "n.nspname NOT IN ('pg_catalog', 'information_schema') \
    AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp%'";

fn q_meta() -> String {
    "SELECT current_database()::text AS db, current_setting('server_version_num')::int AS v".into()
}

fn q_tables() -> String {
    format!(
        "SELECT c.oid::bigint AS oid, n.nspname::text AS schema, c.relname::text AS name, \
           c.relkind::text AS kind, c.relispartition AS is_partition, \
           c.reltuples::float8 AS reltuples, \
           c.relpages::bigint * current_setting('block_size')::bigint AS est_bytes, \
           CASE WHEN c.relkind = 'r' THEN age(c.relfrozenxid)::bigint END AS frozen_age, \
           greatest(s.last_analyze, s.last_autoanalyze)::text AS last_analyze \
         FROM pg_catalog.pg_class c \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_catalog.pg_stat_user_tables s ON s.relid = c.oid \
         WHERE c.relkind IN ('r', 'p') AND {NS_FILTER} \
         ORDER BY 2, 3 LIMIT $1"
    )
}

fn q_columns() -> String {
    format!(
        "SELECT a.attrelid::bigint AS oid, a.attname::text AS name, a.attnum::int AS position, \
           pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type, \
           a.attnotnull AS not_null, \
           pg_catalog.pg_get_expr(d.adbin, d.adrelid) AS default_expr, \
           nullif(a.attidentity::text, '') AS identity, \
           nullif(a.attgenerated::text, '') AS generated \
         FROM pg_catalog.pg_attribute a \
         JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE c.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped AND {NS_FILTER} \
         ORDER BY 1, 3"
    )
}

fn q_constraints() -> String {
    format!(
        "SELECT con.conrelid::bigint AS oid, con.conname::text AS name, \
           con.contype::text AS kind, con.convalidated AS validated, \
           con.condeferrable AS deferrable, \
           (SELECT array_agg(a.attname::text ORDER BY k.ord) \
              FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
              JOIN pg_catalog.pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
           ) AS columns, \
           fn.nspname::text AS ref_schema, fc.relname::text AS ref_table, \
           (SELECT array_agg(a.attname::text ORDER BY k.ord) \
              FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
              JOIN pg_catalog.pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum \
           ) AS ref_columns \
         FROM pg_catalog.pg_constraint con \
         JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_catalog.pg_class fc ON fc.oid = con.confrelid \
         LEFT JOIN pg_catalog.pg_namespace fn ON fn.oid = fc.relnamespace \
         WHERE con.contype IN ('p', 'f') AND {NS_FILTER} \
         ORDER BY 1, 2"
    )
}

fn q_indexes() -> String {
    format!(
        "SELECT i.indrelid::bigint AS oid, ic.relname::text AS name, \
           i.indisunique AS is_unique, i.indisprimary AS is_primary, i.indisvalid AS is_valid, \
           (i.indpred IS NOT NULL) AS is_partial, i.indnkeyatts::int AS nkey, \
           (SELECT array_agg(coalesce(a.attname::text, '<expr>') ORDER BY k.ord) \
              FROM unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
              LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum \
           ) AS columns \
         FROM pg_catalog.pg_index i \
         JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
         JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         WHERE c.relkind IN ('r', 'p') AND {NS_FILTER} \
         ORDER BY 1, 2"
    )
}

/// All discovery statements, exposed for guard tests.
pub fn discovery_queries() -> Vec<(&'static str, String)> {
    vec![
        ("schema.meta", q_meta()),
        ("schema.tables", q_tables()),
        ("schema.columns", q_columns()),
        ("schema.constraints", q_constraints()),
        ("schema.indexes", q_indexes()),
    ]
}

fn get<'r, T>(row: &'r PgRow, query: &'static str, col: &str) -> Result<T, ProfilerError>
where
    T: Decode<'r, Postgres> + Type<Postgres>,
{
    row.try_get::<T, _>(col).map_err(|e| ProfilerError::Decode {
        query,
        message: format!("{col}: {e}"),
    })
}

/// Discover tables, columns, keys and indexes.
pub async fn discover(
    pool: &ReadOnlyPool,
    opts: DiscoverOptions,
) -> Result<CatalogSnapshot, ProfilerError> {
    let mut tx = pool.begin().await?;
    let meta = tx
        .fetch_one(&GuardedQuery::new("schema.meta", q_meta())?)
        .await?;
    let tables = tx
        .fetch_all(&GuardedQuery::new("schema.tables", q_tables())?.bind(opts.max_tables + 1))
        .await?;
    let columns = tx
        .fetch_all(&GuardedQuery::new("schema.columns", q_columns())?)
        .await?;
    let cons = tx
        .fetch_all(&GuardedQuery::new("schema.constraints", q_constraints())?)
        .await?;
    let idx = tx
        .fetch_all(&GuardedQuery::new("schema.indexes", q_indexes())?)
        .await?;
    tx.finish().await?;

    let database: String = get(&meta, "schema.meta", "db")?;
    let server_version_num: i32 = get(&meta, "schema.meta", "v")?;

    let truncated = tables.len() as i64 > opts.max_tables;
    let mut by_oid: BTreeMap<i64, Table> = BTreeMap::new();
    for r in tables.iter().take(opts.max_tables as usize) {
        const Q: &str = "schema.tables";
        let oid: i64 = get(r, Q, "oid")?;
        by_oid.insert(
            oid,
            Table {
                oid,
                schema: get(r, Q, "schema")?,
                name: get(r, Q, "name")?,
                kind: get(r, Q, "kind")?,
                is_partition: get(r, Q, "is_partition")?,
                row_estimate: get(r, Q, "reltuples")?,
                estimated_bytes: get::<Option<i64>>(r, Q, "est_bytes")?.unwrap_or(0),
                frozen_xid_age: get(r, Q, "frozen_age")?,
                last_analyze: get(r, Q, "last_analyze")?,
                columns: Vec::new(),
                primary_key: Vec::new(),
                foreign_keys: Vec::new(),
                indexes: Vec::new(),
            },
        );
    }
    for r in &columns {
        const Q: &str = "schema.columns";
        let oid: i64 = get(r, Q, "oid")?;
        if let Some(t) = by_oid.get_mut(&oid) {
            t.columns.push(Column {
                name: get(r, Q, "name")?,
                position: get(r, Q, "position")?,
                data_type: get(r, Q, "data_type")?,
                not_null: get(r, Q, "not_null")?,
                default_expr: get(r, Q, "default_expr")?,
                identity: get(r, Q, "identity")?,
                generated: get(r, Q, "generated")?,
            });
        }
    }
    for r in &idx {
        const Q: &str = "schema.indexes";
        let oid: i64 = get(r, Q, "oid")?;
        if let Some(t) = by_oid.get_mut(&oid) {
            let nkey: i32 = get(r, Q, "nkey")?;
            let mut cols: Vec<String> =
                get::<Option<Vec<String>>>(r, Q, "columns")?.unwrap_or_default();
            cols.truncate(nkey.max(0) as usize);
            t.indexes.push(Index {
                name: get(r, Q, "name")?,
                key_columns: cols,
                unique: get(r, Q, "is_unique")?,
                primary: get(r, Q, "is_primary")?,
                valid: get(r, Q, "is_valid")?,
                partial: get(r, Q, "is_partial")?,
            });
        }
    }
    for r in &cons {
        const Q: &str = "schema.constraints";
        let oid: i64 = get(r, Q, "oid")?;
        let Some(t) = by_oid.get_mut(&oid) else {
            continue;
        };
        let kind: String = get(r, Q, "kind")?;
        let cols: Vec<String> = get::<Option<Vec<String>>>(r, Q, "columns")?.unwrap_or_default();
        match kind.as_str() {
            "p" => t.primary_key = cols,
            "f" => t.foreign_keys.push(ForeignKey {
                name: get(r, Q, "name")?,
                columns: cols,
                ref_schema: get::<Option<String>>(r, Q, "ref_schema")?.unwrap_or_default(),
                ref_table: get::<Option<String>>(r, Q, "ref_table")?.unwrap_or_default(),
                ref_columns: get::<Option<Vec<String>>>(r, Q, "ref_columns")?.unwrap_or_default(),
                validated: get(r, Q, "validated")?,
                deferrable: get(r, Q, "deferrable")?,
                has_supporting_index: false,
            }),
            _ => {}
        }
    }

    let mut tables: Vec<Table> = by_oid.into_values().collect();
    for t in &mut tables {
        mark_supporting_indexes(t);
    }
    let catalog_hash = catalog_hash(&tables);
    Ok(CatalogSnapshot {
        database,
        server_version_num,
        tables,
        truncated,
        catalog_hash,
    })
}

/// An index supports a FK lookup when it is valid, not partial, and its leading
/// key columns are exactly the FK's column set.
pub fn mark_supporting_indexes(t: &mut Table) {
    let indexes = t.indexes.clone();
    for fk in &mut t.foreign_keys {
        let want: BTreeSet<&str> = fk.columns.iter().map(String::as_str).collect();
        fk.has_supporting_index = !want.is_empty()
            && indexes.iter().any(|ix| {
                ix.valid
                    && !ix.partial
                    && ix.key_columns.len() >= want.len()
                    && ix.key_columns[..want.len()]
                        .iter()
                        .map(String::as_str)
                        .collect::<BTreeSet<_>>()
                        == want
            });
    }
}

/// Structural hash: ignores row estimates, sizes, xid ages and analyze times.
pub fn catalog_hash(tables: &[Table]) -> String {
    let structural: Vec<serde_json::Value> = tables
        .iter()
        .map(|t| {
            serde_json::json!({
                "s": t.schema, "n": t.name, "k": t.kind,
                "c": t.columns, "pk": t.primary_key, "fk": t.foreign_keys, "ix": t.indexes,
            })
        })
        .collect();
    let bytes = serde_json::to_vec(&structural).unwrap_or_default();
    blake3::hash(&bytes).to_hex()[..32].to_string()
}

impl CatalogSnapshot {
    /// Observed claims about the catalog.
    pub fn claims(&self) -> Result<Vec<Claim>, ProfilerError> {
        let mut out = Vec::new();
        for t in &self.tables {
            let subject = Subject::Table {
                schema: t.schema.clone(),
                table: t.name.clone(),
            };
            out.push(
                ClaimBuilder::observed(ClaimKind::TableExists, subject.clone(), "schema.discover")
                    .param("table", t.qualified_name())
                    .param(
                        "rows",
                        if t.row_estimate < 0.0 {
                            "unknown (never analyzed)".to_owned()
                        } else {
                            format!("{:.0}", t.row_estimate)
                        },
                    )
                    .evidence(Evidence::CatalogFact {
                        query_id: "schema.tables".into(),
                        description: "pg_class.reltuples".into(),
                    })
                    .build()?,
            );
            for fk in &t.foreign_keys {
                let from = format!("{}({})", t.qualified_name(), fk.columns.join(", "));
                let to = format!(
                    "{}.{}({})",
                    fk.ref_schema,
                    fk.ref_table,
                    fk.ref_columns.join(", ")
                );
                out.push(
                    ClaimBuilder::observed(
                        ClaimKind::ForeignKeyDeclared,
                        subject.clone(),
                        "schema.discover",
                    )
                    .param("name", &fk.name)
                    .param("from", &from)
                    .param("to", &to)
                    .evidence(Evidence::CatalogFact {
                        query_id: "schema.constraints".into(),
                        description: format!(
                            "pg_constraint {} (validated: {})",
                            fk.name, fk.validated
                        ),
                    })
                    .build()?,
                );
                if !fk.has_supporting_index {
                    out.push(
                        ClaimBuilder::observed(
                            ClaimKind::ForeignKeyUnindexed,
                            subject.clone(),
                            "schema.discover",
                        )
                        .param("name", &fk.name)
                        .param("from", &from)
                        .evidence(Evidence::CatalogFact {
                            query_id: "schema.indexes".into(),
                            description: "no valid, non-partial index with these leading columns"
                                .into(),
                        })
                        .caveat(stratadb_core::LimitCode::FkUnindexedNotChecked)
                        .build()?,
                    );
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table {
            oid: 1,
            schema: "public".into(),
            name: "order_items".into(),
            kind: "r".into(),
            is_partition: false,
            row_estimate: 10.0,
            estimated_bytes: 8192,
            frozen_xid_age: Some(100),
            last_analyze: None,
            columns: vec![],
            primary_key: vec!["id".into()],
            foreign_keys: vec![ForeignKey {
                name: "fk_order".into(),
                columns: vec!["order_id".into()],
                ref_schema: "public".into(),
                ref_table: "orders".into(),
                ref_columns: vec!["id".into()],
                validated: false,
                deferrable: false,
                has_supporting_index: false,
            }],
            indexes: vec![Index {
                name: "pk".into(),
                key_columns: vec!["id".into()],
                unique: true,
                primary: true,
                valid: true,
                partial: false,
            }],
        }
    }

    #[test]
    fn discovery_queries_pass_the_guard() {
        for (id, q) in discovery_queries() {
            stratadb_pg_connector::guard::check(&q).unwrap_or_else(|e| panic!("{id}: {e}\n{q}"));
        }
    }

    #[test]
    fn supporting_index_detection() {
        let mut t = table();
        mark_supporting_indexes(&mut t);
        assert!(!t.foreign_keys[0].has_supporting_index);

        let ix = |cols: &[&str], valid: bool, partial: bool| Index {
            name: "ix".into(),
            key_columns: cols.iter().map(|s| (*s).to_owned()).collect(),
            unique: false,
            primary: false,
            valid,
            partial,
        };
        t.indexes.push(ix(&["order_id", "sku"], true, false));
        mark_supporting_indexes(&mut t);
        assert!(
            t.foreign_keys[0].has_supporting_index,
            "leading column matches"
        );

        let mut t = table();
        t.indexes.push(ix(&["sku", "order_id"], true, false));
        mark_supporting_indexes(&mut t);
        assert!(
            !t.foreign_keys[0].has_supporting_index,
            "non-leading column does not help"
        );

        let mut t = table();
        t.indexes.push(ix(&["order_id"], false, false));
        t.indexes.push(ix(&["order_id"], true, true));
        mark_supporting_indexes(&mut t);
        assert!(
            !t.foreign_keys[0].has_supporting_index,
            "invalid or partial index ignored"
        );
    }

    #[test]
    fn catalog_hash_ignores_statistics() {
        let a = table();
        let mut b = table();
        b.row_estimate = 1e9;
        b.estimated_bytes = 1;
        b.frozen_xid_age = Some(5);
        b.last_analyze = Some("2026-01-01".into());
        assert_eq!(catalog_hash(std::slice::from_ref(&a)), catalog_hash(&[b]));
        let mut c = table();
        c.primary_key = vec!["other".into()];
        assert_ne!(catalog_hash(&[a]), catalog_hash(&[c]));
    }

    #[test]
    fn claims_include_unindexed_fk() {
        let mut t = table();
        mark_supporting_indexes(&mut t);
        let snap = CatalogSnapshot {
            database: "db".into(),
            server_version_num: 160000,
            catalog_hash: catalog_hash(std::slice::from_ref(&t)),
            tables: vec![t],
            truncated: false,
        };
        let claims = snap.claims().expect("claims");
        assert_eq!(claims.len(), 3);
        assert!(
            claims
                .iter()
                .any(|c| c.kind == ClaimKind::ForeignKeyUnindexed)
        );
        assert!(
            claims
                .iter()
                .all(|c| c.status == stratadb_core::Status::Observed)
        );
    }

    /// Needs the fixture database (see TESTING.md §4).
    #[tokio::test]
    #[ignore = "needs PostgreSQL: set STRATADB_TEST_PG_URL"]
    async fn discovers_fixture_schema() {
        use std::str::FromStr;
        let url = std::env::var("STRATADB_TEST_PG_URL").expect("STRATADB_TEST_PG_URL");
        let base = stratadb_pg_connector::PgConnectOptions::from_str(&url).expect("url");
        let pool = ReadOnlyPool::connect_with(base, Default::default())
            .await
            .expect("connect");
        let snap = discover(&pool, DiscoverOptions::default())
            .await
            .expect("discover");
        let names: Vec<String> = snap.tables.iter().map(Table::qualified_name).collect();
        for want in [
            "shop.customers",
            "shop.orders",
            "shop.order_items",
            "shop.payments",
            "shop.events",
        ] {
            assert!(
                names.contains(&want.to_string()),
                "missing {want}: {names:?}"
            );
        }
        let items = snap
            .tables
            .iter()
            .find(|t| t.name == "order_items")
            .expect("order_items");
        let fk = items
            .foreign_keys
            .iter()
            .find(|f| f.ref_table == "orders")
            .expect("fk");
        assert!(!fk.validated, "fixture adds this FK NOT VALID");
    }
}
