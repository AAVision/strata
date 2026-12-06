//! Offline fixture tables: the generator's COPY output parsed into
//! [`MemTable`]s, with catalog metadata matching the fixture DDL. Lets the era
//! engine be evaluated end to end without a database (XS size only: rows are
//! held in memory).

use strata_fixtures::generate::{Counts, GenStats, Size, TABLES, TableStream};
use strata_profiler::schema::{CatalogSnapshot, Column, ForeignKey, Index, Table};

use crate::axis::{self, AxisKind, parse_pg_timestamp, uuidv7_millis};
use crate::mem::MemTable;
use crate::summary::Row;

/// Column types exactly as in the fixture DDL (`format_type` spelling).
fn ddl(table: &str) -> &'static [(&'static str, &'static str, bool)] {
    match table {
        "customers" => &[
            ("id", "bigint", true),
            ("created_at", "timestamp with time zone", true),
            ("email", "text", true),
            ("phone", "text", false),
            ("country", "text", true),
            ("marketing_opt_in", "boolean", true),
        ],
        "orders" => &[
            ("id", "bigint", true),
            ("customer_id", "bigint", true),
            ("created_at", "timestamp with time zone", true),
            ("status", "text", true),
            ("total", "numeric(12,2)", true),
            ("currency", "text", true),
            ("metadata", "jsonb", true),
        ],
        "order_items" => &[
            ("id", "bigint", true),
            ("order_id", "bigint", true),
            ("sku", "text", true),
            ("quantity", "integer", true),
            ("unit_price", "numeric(12,2)", true),
        ],
        "payments" => &[
            ("id", "bigint", true),
            ("order_id", "bigint", true),
            ("created_at", "timestamp with time zone", true),
            ("amount", "numeric(14,2)", true),
            ("method", "text", true),
            ("provider_ref", "text", true),
        ],
        "events" => &[
            ("id", "bigint", true),
            ("created_at", "timestamp with time zone", true),
            ("kind", "text", true),
            ("payload", "jsonb", true),
        ],
        "audit_log" => &[
            ("id", "bigint", true),
            ("created_at", "timestamp with time zone", true),
            ("actor", "text", true),
            ("action", "text", true),
            ("details", "jsonb", true),
        ],
        "sessions" => &[
            ("id", "uuid", true),
            ("user_agent", "text", true),
            ("device", "text", true),
        ],
        _ => &[],
    }
}

fn catalog(table: &str, rows: f64) -> Table {
    let cols = ddl(table);
    let has_created = cols.iter().any(|c| c.0 == "created_at");
    let mut indexes = vec![Index {
        name: format!("{table}_pkey"),
        key_columns: vec!["id".into()],
        unique: true,
        primary: true,
        valid: true,
        partial: false,
    }];
    if has_created {
        indexes.push(Index {
            name: format!("{table}_created_at_idx"),
            key_columns: vec!["created_at".into()],
            unique: false,
            primary: false,
            valid: true,
            partial: false,
        });
    }
    let fk = |name: &str, col: &str, rt: &str, validated: bool, indexed: bool| ForeignKey {
        name: name.into(),
        columns: vec![col.into()],
        ref_schema: "shop".into(),
        ref_table: rt.into(),
        ref_columns: vec!["id".into()],
        validated,
        deferrable: false,
        has_supporting_index: indexed,
    };
    // Same constraints and indexes as the fixture DDL (fixtures/generator/src/main.rs).
    let (foreign_keys, extra_idx): (Vec<ForeignKey>, Vec<&str>) = match table {
        "orders" => (
            vec![fk(
                "orders_customer_id_fkey",
                "customer_id",
                "customers",
                true,
                true,
            )],
            vec!["customer_id"],
        ),
        "payments" => (
            vec![fk(
                "payments_order_id_fkey",
                "order_id",
                "orders",
                true,
                true,
            )],
            vec!["order_id"],
        ),
        "order_items" => (
            vec![fk(
                "order_items_order_id_fkey",
                "order_id",
                "orders",
                false,
                false,
            )],
            vec![],
        ),
        _ => (vec![], vec![]),
    };
    for c in extra_idx {
        indexes.push(Index {
            name: format!("{table}_{c}_idx"),
            key_columns: vec![c.into()],
            unique: false,
            primary: false,
            valid: true,
            partial: false,
        });
    }
    Table {
        oid: (table.bytes().map(u64::from).sum::<u64>() as i64) + 16_384,
        schema: "shop".into(),
        name: table.into(),
        kind: "r".into(),
        is_partition: false,
        row_estimate: rows,
        estimated_bytes: 0,
        frozen_xid_age: None,
        last_analyze: None,
        columns: cols
            .iter()
            .enumerate()
            .map(|(i, (n, t, nn))| Column {
                name: (*n).into(),
                position: i as i32 + 1,
                data_type: (*t).into(),
                not_null: *nn,
                default_expr: None,
                identity: None,
                generated: None,
            })
            .collect(),
        primary_key: vec!["id".into()],
        foreign_keys,
        indexes,
    }
}

/// Catalog of the fixture schema (no rows generated), with planner-style row
/// estimates for the given size.
pub fn catalog_snapshot(size: Size) -> CatalogSnapshot {
    let c = Counts::for_size(size);
    let rows = |t: &str| -> f64 {
        (match t {
            "customers" => c.customers,
            "orders" => c.orders,
            "order_items" => c.orders * 5 / 2,
            "payments" => c.orders * 95 / 100,
            "events" => c.events,
            "audit_log" => c.audit_log,
            _ => c.sessions,
        }) as f64
    };
    CatalogSnapshot {
        database: "strata_fixture (synthetic)".into(),
        server_version_num: 160_000,
        tables: TABLES.iter().map(|(t, _)| catalog(t, rows(t))).collect(),
        truncated: false,
        catalog_hash: "synthetic".into(),
    }
}

fn unescape(field: &str) -> Option<String> {
    if field == "\\N" {
        return None;
    }
    let mut out = String::with_capacity(field.len());
    let mut it = field.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// One fixture table ready for scanning.
#[derive(Debug)]
pub struct FixtureTable {
    pub name: String,
    pub catalog: Table,
    pub axis: Result<axis::Axis, axis::NoAxis>,
    pub source: MemTable,
}

/// Generate every fixture table in memory. Only XS is accepted (S would need GBs of RAM;
/// use a fixture database for S/M).
pub fn generate(seed: u64, size: Size) -> Result<(Vec<FixtureTable>, GenStats), String> {
    if size != Size::Xs {
        return Err("offline evaluation holds rows in memory and supports --size xs only; load S/M into the fixture database and run `strata eval --conn ...`".into());
    }
    let counts = Counts::for_size(size);
    let mut stats = GenStats::default();
    let mut out = Vec::new();
    for (table, _) in TABLES {
        let mut stream = TableStream::new(table, seed, counts);
        let mut lines: Vec<Vec<Option<String>>> = Vec::new();
        let mut buf = String::new();
        loop {
            buf.clear();
            if stream.next_batch(&mut buf, 10_000, &mut stats) == 0 {
                break;
            }
            for line in buf.lines() {
                lines.push(line.split('\t').map(unescape).collect());
            }
        }
        let cat = catalog(table, lines.len() as f64);
        let is_v7 = if cat.columns.first().is_some_and(|c| c.data_type == "uuid") {
            Some(lines.iter().take(100).all(|r| {
                r.first()
                    .cloned()
                    .flatten()
                    .as_deref()
                    .and_then(uuidv7_millis)
                    .is_some()
            }))
        } else {
            None
        };
        let ax = axis::choose(&cat, None, is_v7);
        let source = match &ax {
            Ok(a) => {
                let (specs, _) = crate::columns_for(&cat, a);
                let ai = cat
                    .columns
                    .iter()
                    .position(|c| c.name == a.column)
                    .unwrap_or(0);
                let idx: Vec<usize> = specs
                    .iter()
                    .filter_map(|s| cat.columns.iter().position(|c| c.name == s.name))
                    .collect();
                let rows: Vec<Row> = lines
                    .into_iter()
                    .filter_map(|r| {
                        let av = r.get(ai).cloned().flatten()?;
                        let axis_v = match a.kind {
                            AxisKind::Timestamp => parse_pg_timestamp(&av)?,
                            AxisKind::Uuidv7 => uuidv7_millis(&av)? * 1000,
                            AxisKind::Serial => av.parse().ok()?,
                        };
                        Some(Row {
                            axis: axis_v,
                            values: idx.iter().map(|&i| r.get(i).cloned().flatten()).collect(),
                        })
                    })
                    .collect();
                MemTable::new(specs, rows)
            }
            Err(_) => MemTable::new(Vec::new(), Vec::new()),
        };
        out.push(FixtureTable {
            name: format!("shop.{table}"),
            catalog: cat,
            axis: ax,
            source,
        });
    }
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_unescape() {
        assert_eq!(unescape("\\N"), None);
        assert_eq!(unescape("a\\tb\\\\c").as_deref(), Some("a\tb\\c"));
    }
}
