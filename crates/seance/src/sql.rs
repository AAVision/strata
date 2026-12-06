//! Query builders. Every statement is checked by the SQL guard in tests.
//! Keys are bound as text and cast to the column's catalog type so the
//! primary-key / foreign-key index can be used.

use stratadb_profiler::schema::{Column, Table};

pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub fn rel(schema: &str, table: &str) -> String {
    format!("{}.{}", ident(schema), ident(table))
}

/// A cast target for `$n::type`, or `None` if the catalog type string is not
/// in the safe character set (then the comparison is made as text and the
/// biography records that the lookup could not use an index).
pub fn cast_type(data_type: &str) -> Option<&str> {
    let ok = !data_type.is_empty()
        && data_type.len() <= 64
        && data_type.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, ' ' | '_' | '(' | ')' | ',' | '.' | '[' | ']' | '"')
        })
        && !data_type.contains("--");
    ok.then_some(data_type)
}

/// `"col" = $n::type` (or `"col"::text = $n` when the type is unusual).
pub fn eq(col: &Column, n: usize) -> String {
    match cast_type(&col.data_type) {
        Some(t) => format!("{} = ${n}::{t}", ident(&col.name)),
        None => format!("{}::text = ${n}", ident(&col.name)),
    }
}

pub fn value_expr(col: &Column) -> String {
    format!("left({}::text, 2000)", ident(&col.name))
}

pub fn col<'a>(t: &'a Table, name: &str) -> Option<&'a Column> {
    t.columns.iter().find(|c| c.name == name)
}

/// The row itself: xmin, its age, and every column as (truncated) text.
pub fn fetch_row(t: &Table, pk: &[&Column]) -> String {
    let mut sel = vec![
        "xmin::text AS __xmin".to_owned(),
        "age(xmin)::bigint AS __xmin_age".to_owned(),
    ];
    sel.extend(t.columns.iter().map(value_expr));
    let wh: Vec<String> = pk.iter().enumerate().map(|(i, c)| eq(c, i + 1)).collect();
    format!(
        "SELECT {} FROM {} WHERE {} LIMIT 2",
        sel.join(", "),
        rel(&t.schema, &t.name),
        wh.join(" AND ")
    )
}

/// Up to `n` rows referencing (or referenced by) `cols = values`, with xmin and
/// identifying columns. `n` is bound as the last parameter.
pub fn lookup(t: &Table, cols: &[&Column], show: &[&Column]) -> String {
    let mut sel = vec!["xmin::text AS __xmin".to_owned()];
    sel.extend(show.iter().map(|c| value_expr(c)));
    let wh: Vec<String> = cols.iter().enumerate().map(|(i, c)| eq(c, i + 1)).collect();
    format!(
        "SELECT {} FROM {} WHERE {} LIMIT ${}",
        sel.join(", "),
        rel(&t.schema, &t.name),
        wh.join(" AND "),
        cols.len() + 1
    )
}

/// xmins of PK neighbours on one side (single-column PK).
pub fn neighbours(t: &Table, pk: &Column, after: bool) -> String {
    let (op, dir) = if after { (">", "ASC") } else { ("<", "DESC") };
    let cmp = match cast_type(&pk.data_type) {
        Some(ty) => format!("{} {op} $1::{ty}", ident(&pk.name)),
        None => format!("{}::text {op} $1", ident(&pk.name)),
    };
    format!(
        "SELECT xmin::text AS x, {}::text AS k FROM {} WHERE {cmp} ORDER BY {} {dir} LIMIT $2",
        ident(&pk.name),
        rel(&t.schema, &t.name),
        ident(&pk.name)
    )
}

/// Which of the given parent keys have at least one child row.
pub fn children_present(child: &Table, fk: &Column) -> String {
    let arr = match cast_type(&fk.data_type) {
        Some(ty) if !ty.contains('[') => format!("$1::text[]::{ty}[]"),
        _ => "$1::text[]".into(),
    };
    let lhs = if arr == "$1::text[]" {
        format!("{}::text", ident(&fk.name))
    } else {
        ident(&fk.name)
    };
    format!(
        "SELECT DISTINCT {}::text AS k FROM {} WHERE {lhs} = ANY({arr})",
        ident(&fk.name),
        rel(&child.schema, &child.name)
    )
}

pub const COMMIT_TS: &str = "SELECT pg_xact_commit_timestamp($1::xid)::text AS ts";
pub const TRACK_COMMIT_TS: &str = "SELECT current_setting('track_commit_timestamp') AS v";

#[cfg(test)]
mod tests {
    use super::*;
    use stratadb_pg_connector::GuardedQuery;
    use stratadb_profiler::schema::Column;

    fn c(name: &str, t: &str) -> Column {
        Column {
            name: name.into(),
            position: 1,
            data_type: t.into(),
            not_null: true,
            default_expr: None,
            identity: None,
            generated: None,
        }
    }

    fn t(cols: Vec<Column>) -> Table {
        Table {
            oid: 1,
            schema: "shop".into(),
            name: "orders".into(),
            kind: "r".into(),
            is_partition: false,
            row_estimate: 1.0,
            estimated_bytes: 0,
            frozen_xid_age: Some(10),
            last_analyze: None,
            columns: cols,
            primary_key: vec!["id".into()],
            foreign_keys: vec![],
            indexes: vec![],
        }
    }

    #[test]
    fn every_statement_passes_the_guard() {
        let types = [
            "bigint",
            "uuid",
            "text",
            "numeric(12,2)",
            "character varying(20)",
            "timestamp with time zone",
            "\"MyEnum\"",
        ];
        for ty in types {
            let table = t(vec![c("id", ty), c("status", "text"), c("data", "jsonb")]);
            let pk = col(&table, "id").expect("pk");
            let st = col(&table, "status").expect("status");
            for sql in [
                fetch_row(&table, &[pk]),
                lookup(&table, &[pk], &[pk, st]),
                neighbours(&table, pk, true),
                neighbours(&table, pk, false),
                children_present(&table, pk),
                COMMIT_TS.to_owned(),
                TRACK_COMMIT_TS.to_owned(),
            ] {
                GuardedQuery::new("t", sql.clone()).unwrap_or_else(|e| panic!("{ty}: {sql}: {e}"));
            }
        }
    }

    #[test]
    fn unusual_types_fall_back_to_text() {
        assert_eq!(cast_type("bigint; DROP TABLE x"), None);
        assert_eq!(cast_type("int--x"), None);
        assert_eq!(eq(&c("id", "weird;type"), 1), "\"id\"::text = $1");
        assert_eq!(eq(&c("id", "bigint"), 2), "\"id\" = $2::bigint");
    }
}
