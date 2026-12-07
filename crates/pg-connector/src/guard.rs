//! Layer 4 of read-only enforcement: a parser-based SQL guard.
//!
//! Every statement Strata sends to the target database must pass
//! [`check`]. It accepts exactly one `SELECT`/`VALUES` query (CTEs allowed),
//! or `EXPLAIN` of such a query **without** `ANALYZE`. Every function call must
//! be on [`ALLOWED_FUNCTIONS`]. An allow-list is used rather than a deny-list
//! because PostgreSQL has side-effecting functions that are legal inside
//! read-only transactions (`pg_terminate_backend`, `pg_advisory_lock`,
//! `set_config`, `pg_sleep`, `dblink`, `lo_*`, `txid_current`, ...).
//!
//! This guard is one layer of five (see `docs/security.md` §2). It does not
//! have to be perfect, because the server-side read-only layers stand behind
//! it, but it must never accept a statement form it does not understand.

use std::fmt;
use std::ops::ControlFlow;

use sqlparser::ast::{
    DescribeAlias, Expr, ObjectName, ObjectNamePart, Query, Select, Statement, TableFactor, Visit,
    Visitor,
};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

/// Functions the internal query builder is allowed to call. Lower-case,
/// unqualified (or qualified with `pg_catalog`).
pub const ALLOWED_FUNCTIONS: &[&str] = &[
    // aggregates
    "count",
    "sum",
    "avg",
    "min",
    "max",
    "stddev",
    "stddev_samp",
    "variance",
    "bool_and",
    "bool_or",
    "array_agg",
    "string_agg",
    "jsonb_agg",
    "json_agg",
    "percentile_disc",
    "percentile_cont",
    "mode",
    "jsonb_object_agg",
    // scalar, pure
    "coalesce",
    "nullif",
    "greatest",
    "least",
    "length",
    "octet_length",
    "char_length",
    "lower",
    "upper",
    "btrim",
    "ltrim",
    "rtrim",
    "left",
    "right",
    "translate",
    "replace",
    // Pure text function (no side effects); the field migration helper's
    // email rules are built from it.
    "regexp_replace",
    "md5",
    "abs",
    "round",
    "floor",
    "ceil",
    "ln",
    "log",
    "trunc",
    "sign",
    "mod",
    "width_bucket",
    "date_trunc",
    "date_part",
    "to_timestamp",
    "now",
    "array_length",
    "array_position",
    "cardinality",
    "unnest",
    "generate_subscripts",
    "quote_ident",
    "format_type",
    "jsonb_typeof",
    "jsonb_object_keys",
    "jsonb_array_length",
    "jsonb_build_object",
    "json_build_object",
    "to_jsonb",
    "row_to_json",
    "jsonb_strip_nulls",
    // catalog and session introspection (read-only)
    "current_setting",
    "current_database",
    "current_user",
    "current_schema",
    "session_user",
    "version",
    "pg_is_in_recovery",
    "has_table_privilege",
    "has_schema_privilege",
    "has_database_privilege",
    "pg_has_role",
    "pg_get_expr",
    "pg_get_constraintdef",
    "pg_get_indexdef",
    "pg_get_serial_sequence",
    "pg_relation_size",
    "pg_total_relation_size",
    "pg_table_size",
    "pg_indexes_size",
    "obj_description",
    "col_description",
    "pg_column_size",
    "age",
    "mxid_age",
    "pg_xact_commit_timestamp",
    "pg_current_snapshot",
    "pg_snapshot_xmin",
    "pg_last_xact_replay_timestamp",
    "pg_postmaster_start_time",
    "txid_snapshot_xmin",
];

/// EXPLAIN options that never execute the query.
const ALLOWED_EXPLAIN_OPTIONS: &[&str] =
    &["format", "costs", "verbose", "settings", "generic_plan"];

/// Why a statement was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    Parse(String),
    Empty,
    MultipleStatements(usize),
    StatementNotAllowed(String),
    ExplainAnalyze,
    ExplainOptionNotAllowed(String),
    LockingClause,
    SelectInto,
    FunctionNotAllowed(String),
    QualifiedNameNotAllowed(String),
    TableFactorNotAllowed(String),
    ClauseNotAllowed(String),
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardError::Parse(e) => write!(f, "statement could not be parsed, rejected: {e}"),
            GuardError::Empty => write!(f, "empty statement"),
            GuardError::MultipleStatements(n) => write!(f, "{n} statements; exactly one allowed"),
            GuardError::StatementNotAllowed(s) => write!(f, "statement type not allowed: {s}"),
            GuardError::ExplainAnalyze => {
                write!(f, "EXPLAIN ANALYZE executes the query; not allowed")
            }
            GuardError::ExplainOptionNotAllowed(o) => write!(f, "EXPLAIN option not allowed: {o}"),
            GuardError::LockingClause => {
                write!(f, "row-locking clauses (FOR UPDATE/SHARE) not allowed")
            }
            GuardError::SelectInto => write!(f, "SELECT INTO creates a table; not allowed"),
            GuardError::FunctionNotAllowed(n) => write!(f, "function not on the allow-list: {n}"),
            GuardError::QualifiedNameNotAllowed(n) => {
                write!(
                    f,
                    "function must be unqualified or pg_catalog-qualified: {n}"
                )
            }
            GuardError::TableFactorNotAllowed(t) => write!(f, "FROM item not allowed: {t}"),
            GuardError::ClauseNotAllowed(c) => write!(f, "clause not allowed: {c}"),
        }
    }
}

impl std::error::Error for GuardError {}

/// Check one SQL statement. `Ok(())` means it may be sent to the target database.
pub fn check(sql: &str) -> Result<(), GuardError> {
    let statements = Parser::parse_sql(&PostgreSqlDialect {}, sql)
        .map_err(|e| GuardError::Parse(e.to_string()))?;
    match statements.len() {
        0 => return Err(GuardError::Empty),
        1 => {}
        n => return Err(GuardError::MultipleStatements(n)),
    }
    let mut v = GuardVisitor { depth: 0 };
    match statements[0].visit(&mut v) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(e) => Err(e),
    }
}

struct GuardVisitor {
    depth: usize,
}

fn statement_name(s: &Statement) -> String {
    let text = s.to_string();
    text.split_whitespace().next().unwrap_or("?").to_uppercase()
}

fn check_function_name(name: &ObjectName) -> Result<(), GuardError> {
    let parts: Vec<String> = name
        .0
        .iter()
        .map(|p| match p {
            ObjectNamePart::Identifier(i) => Ok(i.value.to_lowercase()),
            other => Err(GuardError::FunctionNotAllowed(other.to_string())),
        })
        .collect::<Result<_, _>>()?;
    let func = match parts.as_slice() {
        [f] => f,
        [schema, f] if schema == "pg_catalog" => f,
        _ => return Err(GuardError::QualifiedNameNotAllowed(name.to_string())),
    };
    if ALLOWED_FUNCTIONS.contains(&func.as_str()) {
        Ok(())
    } else {
        Err(GuardError::FunctionNotAllowed(func.clone()))
    }
}

fn brk<T>(r: Result<(), GuardError>) -> ControlFlow<GuardError, T>
where
    T: Default,
{
    match r {
        Ok(()) => ControlFlow::Continue(T::default()),
        Err(e) => ControlFlow::Break(e),
    }
}

impl Visitor for GuardVisitor {
    type Break = GuardError;

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<Self::Break> {
        let top = self.depth == 0;
        self.depth += 1;
        match statement {
            Statement::Query(_) => ControlFlow::Continue(()),
            Statement::Explain {
                describe_alias,
                analyze,
                query_plan,
                estimate,
                statement: inner,
                options,
                ..
            } if top => {
                if *analyze {
                    return ControlFlow::Break(GuardError::ExplainAnalyze);
                }
                if !matches!(describe_alias, DescribeAlias::Explain) || *query_plan || *estimate {
                    return ControlFlow::Break(GuardError::StatementNotAllowed(statement_name(
                        statement,
                    )));
                }
                for opt in options.iter().flatten() {
                    let name = opt.name.value.to_lowercase();
                    if name == "analyze" {
                        return ControlFlow::Break(GuardError::ExplainAnalyze);
                    }
                    if !ALLOWED_EXPLAIN_OPTIONS.contains(&name.as_str()) {
                        return ControlFlow::Break(GuardError::ExplainOptionNotAllowed(name));
                    }
                }
                if !matches!(inner.as_ref(), Statement::Query(_)) {
                    return ControlFlow::Break(GuardError::StatementNotAllowed(statement_name(
                        inner,
                    )));
                }
                ControlFlow::Continue(())
            }
            other => ControlFlow::Break(GuardError::StatementNotAllowed(statement_name(other))),
        }
    }

    fn post_visit_statement(&mut self, _statement: &Statement) -> ControlFlow<Self::Break> {
        self.depth = self.depth.saturating_sub(1);
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<Self::Break> {
        if !query.locks.is_empty() {
            return ControlFlow::Break(GuardError::LockingClause);
        }
        if query.for_clause.is_some() {
            return ControlFlow::Break(GuardError::ClauseNotAllowed("FOR".into()));
        }
        if query.settings.is_some() || query.format_clause.is_some() {
            return ControlFlow::Break(GuardError::ClauseNotAllowed("SETTINGS/FORMAT".into()));
        }
        if !query.pipe_operators.is_empty() {
            return ControlFlow::Break(GuardError::ClauseNotAllowed("pipe operator".into()));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<Self::Break> {
        if select.into.is_some() {
            return ControlFlow::Break(GuardError::SelectInto);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> ControlFlow<Self::Break> {
        match tf {
            TableFactor::Table {
                name,
                args: Some(_),
                ..
            } => brk(check_function_name(name)),
            TableFactor::Function { name, .. } => brk(check_function_name(name)),
            TableFactor::Table { .. }
            | TableFactor::Derived { .. }
            | TableFactor::TableFunction { .. }
            | TableFactor::UNNEST { .. }
            | TableFactor::NestedJoin { .. } => ControlFlow::Continue(()),
            other => {
                let s = other.to_string();
                let head: String = s.chars().take(40).collect();
                ControlFlow::Break(GuardError::TableFactorNotAllowed(head))
            }
        }
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<Self::Break> {
        if let Expr::Function(f) = expr {
            return brk(check_function_name(&f.name));
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(sql: &str) {
        if let Err(e) = check(sql) {
            panic!("expected OK for {sql:?}, got {e}");
        }
    }

    fn rejected(sql: &str) -> GuardError {
        match check(sql) {
            Ok(()) => panic!("expected rejection for {sql:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn accepts_plain_reads() {
        ok("SELECT 1");
        ok("SELECT 1;");
        ok(
            "select count(*) FILTER (WHERE x IS NULL), avg(length(y)) from public.t where a >= $1 and a < $2",
        );
        ok("WITH w AS (SELECT a FROM t ORDER BY a LIMIT 10) SELECT * FROM w");
        ok("VALUES (1), (2)");
        ok("SELECT a FROM t UNION ALL SELECT b FROM u");
        ok(
            "SELECT translate(col, '0123456789', '9999999999') AS shape, count(*) FROM t GROUP BY 1 ORDER BY 2 DESC LIMIT 16",
        );
        ok("SELECT k FROM t, unnest(t.arr) AS e(k)");
        ok("SELECT pg_catalog.format_type(a.atttypid, a.atttypmod) FROM pg_catalog.pg_attribute a");
        ok("SELECT xmin::text::bigint, age(xmin) FROM t WHERE id = $1");
        ok("SELECT * FROM t TABLESAMPLE SYSTEM (1) REPEATABLE (42)");
        ok("SELECT current_setting('transaction_read_only')");
        ok("SELECT * FROM unnest(ARRAY[1,2]) WITH ORDINALITY AS u(v, i)");
        ok("-- comment\nSELECT 1 /* block ; DROP TABLE x */");
    }

    #[test]
    fn accepts_explain_without_analyze() {
        ok("EXPLAIN SELECT * FROM t");
        ok("EXPLAIN (FORMAT JSON) SELECT * FROM t WHERE a = $1");
        ok("EXPLAIN (COSTS true, VERBOSE) SELECT 1");
    }

    #[test]
    fn rejects_explain_analyze_in_every_spelling() {
        assert_eq!(
            rejected("EXPLAIN ANALYZE SELECT 1"),
            GuardError::ExplainAnalyze
        );
        assert_eq!(
            rejected("EXPLAIN (ANALYZE) SELECT 1"),
            GuardError::ExplainAnalyze
        );
        assert_eq!(
            rejected("EXPLAIN (FORMAT JSON, ANALYZE true) SELECT 1"),
            GuardError::ExplainAnalyze
        );
        assert_eq!(
            rejected("explain (analyze false) select 1"),
            GuardError::ExplainAnalyze
        );
        assert!(matches!(
            rejected("EXPLAIN (BUFFERS) SELECT 1"),
            GuardError::ExplainOptionNotAllowed(_)
        ));
        assert!(matches!(
            rejected("EXPLAIN DELETE FROM t"),
            GuardError::StatementNotAllowed(_)
        ));
    }

    #[test]
    fn rejects_writes_and_ddl() {
        let cases = [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "MERGE INTO t USING u ON t.id = u.id WHEN MATCHED THEN DELETE",
            "TRUNCATE t",
            "CREATE TABLE x (a int)",
            "CREATE TEMP TABLE x (a int)",
            "CREATE TEMPORARY TABLE x AS SELECT 1",
            "DROP TABLE t",
            "ALTER TABLE t ADD COLUMN b int",
            "CREATE INDEX i ON t(a)",
            "COPY t FROM STDIN",
            "COPY t TO STDOUT",
            "GRANT SELECT ON t TO public",
            "REVOKE SELECT ON t FROM public",
            "COMMENT ON TABLE t IS 'x'",
            "VACUUM t",
            "ANALYZE t",
            "SET statement_timeout = 0",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "RESET ALL",
            "BEGIN",
            "COMMIT",
            "ROLLBACK",
            "START TRANSACTION READ WRITE",
            "LISTEN ch",
            "NOTIFY ch",
            "LOCK TABLE t IN ACCESS EXCLUSIVE MODE",
            "PREPARE p AS DELETE FROM t",
            "EXECUTE p",
            "DEALLOCATE p",
            "CALL proc()",
            "DO $$ BEGIN DELETE FROM t; END $$",
            "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 $$ LANGUAGE sql",
            "REFRESH MATERIALIZED VIEW mv",
            "DISCARD ALL",
            "SAVEPOINT s",
        ];
        for sql in cases {
            let _ = rejected(sql);
        }
    }

    #[test]
    fn rejects_multiple_statements_and_tricks() {
        assert_eq!(
            rejected("SELECT 1; DELETE FROM t"),
            GuardError::MultipleStatements(2)
        );
        assert_eq!(
            rejected("SELECT 1; -- \n DELETE FROM t"),
            GuardError::MultipleStatements(2)
        );
        assert_eq!(
            rejected("SELECT 1; SELECT 2"),
            GuardError::MultipleStatements(2)
        );
        assert_eq!(rejected(""), GuardError::Empty);
        assert_eq!(rejected("   ;  "), GuardError::Empty);
        let _ = rejected("SELECT 'unterminated");
    }

    #[test]
    fn rejects_data_modifying_ctes() {
        let _ = rejected("WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d");
        let _ = rejected("WITH u AS (UPDATE t SET a = 1 RETURNING a) SELECT * FROM u");
        let _ = rejected("WITH i AS (INSERT INTO t VALUES (1) RETURNING *) SELECT 1");
    }

    #[test]
    fn rejects_locking_and_select_into() {
        assert_eq!(
            rejected("SELECT * FROM t FOR UPDATE"),
            GuardError::LockingClause
        );
        assert_eq!(
            rejected("SELECT * FROM t FOR SHARE"),
            GuardError::LockingClause
        );
        // sqlparser cannot parse this form; unparseable statements are rejected too.
        let _ = rejected("SELECT * FROM t FOR NO KEY UPDATE");
        let _ = rejected("SELECT * FROM t FOR KEY SHARE SKIP LOCKED");
        assert_eq!(
            rejected("SELECT * FROM t FOR UPDATE SKIP LOCKED"),
            GuardError::LockingClause
        );
        assert_eq!(
            rejected("SELECT * INTO newtable FROM t"),
            GuardError::SelectInto
        );
        assert_eq!(
            rejected("SELECT * INTO TEMP newtable FROM t"),
            GuardError::SelectInto
        );
    }

    #[test]
    fn rejects_side_effecting_functions() {
        let cases = [
            "SELECT pg_terminate_backend(123)",
            "SELECT pg_cancel_backend(123)",
            "SELECT pg_advisory_lock(1)",
            "SELECT pg_advisory_xact_lock(1)",
            "SELECT pg_sleep(10)",
            "SELECT set_config('default_transaction_read_only', 'off', false)",
            "SELECT nextval('s')",
            "SELECT setval('s', 1)",
            "SELECT txid_current()",
            "SELECT pg_current_xact_id()",
            "SELECT pg_notify('c', 'x')",
            "SELECT lo_import('/etc/passwd')",
            "SELECT pg_read_file('/etc/passwd')",
            "SELECT * FROM dblink('host=x', 'DELETE FROM t') AS t(a int)",
            "SELECT pg_reload_conf()",
            "SELECT 1 WHERE pg_sleep(1) IS NULL",
            "SELECT (SELECT pg_terminate_backend(pid) FROM pg_stat_activity LIMIT 1)",
            "SELECT * FROM t WHERE a IN (SELECT nextval('s'))",
            "SELECT count(*) OVER (PARTITION BY pg_advisory_lock(1))",
            "SELECT * FROM generate_series(1, 10)",
            "SELECT myschema.myfunc()",
            "SELECT public.count(*)",
        ];
        for sql in cases {
            match rejected(sql) {
                GuardError::FunctionNotAllowed(_) | GuardError::QualifiedNameNotAllowed(_) => {}
                other => panic!("{sql}: unexpected rejection {other}"),
            }
        }
    }

    #[test]
    fn function_names_are_case_insensitive_and_pg_catalog_ok() {
        ok("SELECT COUNT(*) FROM t");
        ok("SELECT pg_catalog.count(*) FROM t");
        assert!(matches!(
            rejected("SELECT PG_SLEEP(1)"),
            GuardError::FunctionNotAllowed(_)
        ));
        assert!(matches!(
            rejected("SELECT pg_catalog.pg_sleep(1)"),
            GuardError::FunctionNotAllowed(_)
        ));
    }

    mod props {
        use proptest::prelude::*;

        use super::super::check;

        fn ident() -> impl Strategy<Value = String> {
            "[a-z][a-z0-9_]{0,15}".prop_filter("not a keyword", |s| {
                !matches!(
                    s.as_str(),
                    "select"
                        | "from"
                        | "where"
                        | "limit"
                        | "order"
                        | "group"
                        | "by"
                        | "as"
                        | "and"
                        | "or"
                        | "not"
                        | "null"
                        | "is"
                        | "in"
                        | "on"
                        | "for"
                        | "into"
                        | "with"
                        | "union"
                        | "all"
                        | "asc"
                        | "desc"
                        | "end"
                        | "case"
                        | "when"
                        | "then"
                        | "else"
                        | "like"
                        | "join"
                        | "left"
                        | "right"
                        | "inner"
                        | "outer"
                        | "full"
                        | "cross"
                        | "natural"
                        | "using"
                        | "having"
                        | "offset"
                        | "fetch"
                        | "values"
                        | "table"
                        | "true"
                        | "false"
                        | "distinct"
                        | "between"
                        | "any"
                        | "some"
                        | "exists"
                        | "cast"
                        | "array"
                        | "window"
                        | "over"
                        | "filter"
                        | "lateral"
                        | "only"
                        | "except"
                        | "intersect"
                        | "default"
                        | "user"
                        | "do"
                        | "to"
                        | "of"
                        | "set"
                        | "row"
                        | "rows"
                        | "first"
                        | "next"
                        | "collate"
                        | "interval"
                        | "escape"
                        | "ilike"
                        | "similar"
                )
            })
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(512))]

            /// The guard never panics, whatever the input.
            #[test]
            fn never_panics(s in ".{0,200}") {
                let _ = check(&s);
            }

            /// Shapes produced by the internal query builder are accepted.
            #[test]
            fn builder_shapes_accepted(
                schema in ident(), table in ident(), col in ident(), axis in ident(),
                agg in prop::sample::select(vec!["count", "min", "max", "avg"]),
                limit in 1u32..100_000,
            ) {
                let sql = format!(
                    "SELECT {agg}(\"{col}\"), count(*) FILTER (WHERE \"{col}\" IS NULL) \
                     FROM \"{schema}\".\"{table}\" WHERE \"{axis}\" >= $1 AND \"{axis}\" < $2 \
                     ORDER BY 1 LIMIT {limit}"
                );
                prop_assert!(check(&sql).is_ok(), "{}", sql);
            }

            /// Appending a second statement to any accepted query is rejected.
            #[test]
            fn appended_statement_rejected(table in ident(), tail in prop::sample::select(vec![
                "DELETE FROM t", "DROP TABLE t", "UPDATE t SET a = 1", "SELECT 1",
                "SET transaction_read_only = off", "COMMIT",
            ])) {
                let sql = format!("SELECT * FROM \"{table}\"; {tail}");
                prop_assert!(check(&sql).is_err());
            }
        }
    }
}
