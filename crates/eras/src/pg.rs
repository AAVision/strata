//! PostgreSQL [`TableSource`]: window plans from `pg_stats` / min-max probes,
//! and index range samples (`sampling-and-signatures.md` §2–3, `sampled` mode).
//!
//! Every statement is a [`GuardedQuery`] run in its own short READ ONLY
//! transaction (ADR-0011). The first sample query of each table is checked
//! with the EXPLAIN cost guard, so a missing index cannot turn sampling into
//! repeated full scans.

use strata_pg_connector::explain::{CostPolicy, estimate};
use strata_pg_connector::{Bind, GuardedQuery, ReadOnlyPool, Row};
use strata_profiler::schema::Table;

use crate::ErasError;
use crate::axis::{Axis, AxisKind, parse_pg_timestamp, uuidv7_lower_bound, uuidv7_millis};
use crate::scan::{BoxFut, Plan, TableSource};
use crate::summary::{ColKind, ColumnSpec, MAX_JSON_BYTES, MAX_VALUE_CHARS, Row as SampleRow};

/// Double-quote an identifier.
pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// ISO timestamp with microseconds, for `$n::timestamptz` binds.
pub fn ts_bind(us: i64) -> String {
    let base = crate::axis::format_micros(us);
    format!(
        "{}.{:06}Z",
        base.trim_end_matches('Z'),
        us.rem_euclid(1_000_000)
    )
}

/// The SQL pieces for one table; built once, checked by the guard in tests.
#[derive(Debug, Clone)]
pub struct Sql {
    pub sample: String,
    /// All sub-ranges of a batch in one statement: `$1`/`$2` are text arrays
    /// of range bounds, `$3` the per-range limit. Each range is still an
    /// index range scan returning the same rows as `sample`.
    pub sample_batch: String,
    pub min: String,
    pub max: String,
    pub histogram: String,
}

fn axis_select(axis: &Axis) -> String {
    let c = ident(&axis.column);
    match axis.kind {
        AxisKind::Timestamp => format!("(date_part('epoch', {c}) * 1000000)::bigint"),
        AxisKind::Uuidv7 => format!("{c}::text"),
        AxisKind::Serial => format!("{c}::bigint"),
    }
}

fn axis_filter(axis: &Axis) -> String {
    let c = ident(&axis.column);
    match axis.kind {
        AxisKind::Timestamp => format!("{c} >= $1::timestamptz AND {c} < $2::timestamptz"),
        AxisKind::Uuidv7 => format!("{c} >= $1::uuid AND {c} < $2::uuid"),
        AxisKind::Serial => format!("{c} >= $1::bigint AND {c} < $2::bigint"),
    }
}

/// SQL type the range bounds are cast to (matches `axis_filter`).
fn axis_cast(axis: &Axis) -> &'static str {
    match axis.kind {
        AxisKind::Timestamp => "timestamptz",
        AxisKind::Uuidv7 => "uuid",
        AxisKind::Serial => "bigint",
    }
}

fn value_select(spec: &ColumnSpec) -> String {
    let c = ident(&spec.name);
    match spec.kind {
        ColKind::Numeric => format!("{c}::text"),
        ColKind::Json => format!("left({c}::text, {MAX_JSON_BYTES})"),
        _ => format!("left({c}::text, {})", MAX_VALUE_CHARS + 1),
    }
}

pub fn build_sql(schema: &str, table: &str, axis: &Axis, specs: &[ColumnSpec]) -> Sql {
    let rel = format!("{}.{}", ident(schema), ident(table));
    let ac = ident(&axis.column);
    let mut cols = vec![format!("{} AS __axis", axis_select(axis))];
    cols.extend(specs.iter().map(value_select));
    let cast = axis_cast(axis);
    Sql {
        sample: format!(
            "SELECT {} FROM {rel} WHERE {} ORDER BY {ac} LIMIT $3",
            cols.join(", "),
            axis_filter(axis)
        ),
        sample_batch: format!(
            "SELECT r.i::bigint AS __i, s.* \
             FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS r(lo, hi, i) \
             CROSS JOIN LATERAL (SELECT {} FROM {rel} \
               WHERE {ac} >= r.lo::{cast} AND {ac} < r.hi::{cast} ORDER BY {ac} LIMIT $3) s \
             ORDER BY r.i, s.__axis",
            cols.join(", ")
        ),
        min: format!(
            "SELECT {} AS v FROM {rel} WHERE {ac} IS NOT NULL ORDER BY {ac} ASC LIMIT 1",
            axis_select(axis)
        ),
        max: format!(
            "SELECT {} AS v FROM {rel} WHERE {ac} IS NOT NULL ORDER BY {ac} DESC LIMIT 1",
            axis_select(axis)
        ),
        histogram: "SELECT histogram_bounds::text AS hb FROM pg_catalog.pg_stats \
                    WHERE schemaname = $1 AND tablename = $2 AND attname = $3"
            .into(),
    }
}

/// Parse a PostgreSQL array literal of scalars: `{a,"b c",d}`.
pub fn parse_array_literal(s: &str) -> Vec<String> {
    let s = s.trim();
    let inner = s
        .strip_prefix('{')
        .and_then(|x| x.strip_suffix('}'))
        .unwrap_or(s);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() || !out.is_empty() {
        out.push(cur);
    }
    out
}

/// Convert an axis value read from SQL to the internal `i64`.
fn axis_from_text(kind: AxisKind, s: &str) -> Option<i64> {
    match kind {
        AxisKind::Timestamp => parse_pg_timestamp(s),
        AxisKind::Uuidv7 => uuidv7_millis(s).map(|ms| ms * 1000),
        AxisKind::Serial => s.trim().parse().ok(),
    }
}

pub struct PgTableSource<'p> {
    pool: &'p ReadOnlyPool,
    schema: String,
    table: String,
    axis: Axis,
    specs: Vec<ColumnSpec>,
    sql: Sql,
    row_estimate: f64,
    policy: CostPolicy,
    cost_checked: bool,
    /// Batched sampling failed once (reason); later batches use one query per range.
    pub batch_fallback: Option<String>,
    pub queries: u64,
}

impl std::fmt::Debug for PgTableSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgTableSource")
            .field("table", &format!("{}.{}", self.schema, self.table))
            .field("axis", &self.axis.column)
            .field("columns", &self.specs.len())
            .finish()
    }
}

impl<'p> PgTableSource<'p> {
    pub fn new(
        pool: &'p ReadOnlyPool,
        t: &Table,
        axis: Axis,
        specs: Vec<ColumnSpec>,
        policy: CostPolicy,
    ) -> Self {
        let sql = build_sql(&t.schema, &t.name, &axis, &specs);
        Self {
            pool,
            schema: t.schema.clone(),
            table: t.name.clone(),
            axis,
            specs,
            sql,
            row_estimate: t.row_estimate,
            policy,
            cost_checked: false,
            batch_fallback: None,
            queries: 0,
        }
    }

    /// Range bound as text, cast in SQL to the axis type.
    fn bound_text(&self, v: i64, upper: bool) -> String {
        match self.axis.kind {
            AxisKind::Timestamp => ts_bind(v),
            AxisKind::Uuidv7 => {
                let ms = v.div_euclid(1000) + i64::from(upper && v.rem_euclid(1000) != 0);
                uuidv7_lower_bound(ms)
            }
            AxisKind::Serial => v.to_string(),
        }
    }

    fn decode(&self, r: &strata_pg_connector::PgRow, base: usize) -> Option<SampleRow> {
        let axis = match self.axis.kind {
            AxisKind::Uuidv7 => r
                .try_get::<String, _>(base)
                .ok()
                .and_then(|s| uuidv7_millis(&s))
                .map(|m| m * 1000),
            _ => r.try_get::<i64, _>(base).ok(),
        }?;
        let values = (0..self.specs.len())
            .map(|i| r.try_get::<Option<String>, _>(base + 1 + i).ok().flatten())
            .collect();
        Some(SampleRow { axis, values })
    }

    /// Cost guard: EXPLAIN one ordinary range query before the first fetch.
    async fn check_cost(&mut self, lo: i64, hi: i64, n: usize) -> Result<(), ErasError> {
        if self.cost_checked {
            return Ok(());
        }
        let q = self
            .binds(
                GuardedQuery::new("eras.sample", self.sql.sample.clone())?,
                lo,
                hi,
            )
            .bind(n as i64);
        let mut tx = self.pool.begin().await?;
        let est = estimate(&mut tx, &q).await?;
        tx.finish().await?;
        self.policy.check(&est)?;
        self.cost_checked = true;
        Ok(())
    }

    async fn sample_batch_inner(
        &mut self,
        ranges: &[(i64, i64)],
        n: usize,
    ) -> Result<Vec<Vec<SampleRow>>, ErasError> {
        let Some(&(lo0, hi0)) = ranges.first() else {
            return Ok(Vec::new());
        };
        self.check_cost(lo0, hi0, n).await?;
        if self.batch_fallback.is_none() {
            let los: Vec<String> = ranges
                .iter()
                .map(|&(lo, _)| self.bound_text(lo, false))
                .collect();
            let his: Vec<String> = ranges
                .iter()
                .map(|&(_, hi)| self.bound_text(hi, true))
                .collect();
            let q = GuardedQuery::new("eras.sample_batch", self.sql.sample_batch.clone())?
                .bind(Bind::TextArray(los))
                .bind(Bind::TextArray(his))
                .bind(n as i64);
            let attempt = async {
                let mut tx = self.pool.begin().await?;
                let rows = tx.fetch_all(&q).await?;
                tx.finish().await?;
                Ok::<_, ErasError>(rows)
            }
            .await;
            match attempt {
                Ok(rows) => {
                    self.queries += 1;
                    let mut out: Vec<Vec<SampleRow>> = vec![Vec::new(); ranges.len()];
                    for r in &rows {
                        let Ok(i) = r.try_get::<i64, _>(0) else {
                            continue;
                        };
                        let Some(slot) = usize::try_from(i - 1).ok().and_then(|i| out.get_mut(i))
                        else {
                            continue;
                        };
                        if let Some(row) = self.decode(r, 1) {
                            slot.push(row);
                        }
                    }
                    return Ok(out);
                }
                Err(ErasError::Cancelled) => return Err(ErasError::Cancelled),
                Err(e) => {
                    // Never fail a scan over the optimisation: fall back to one query per range.
                    self.batch_fallback = Some(e.to_string());
                }
            }
        }
        let mut out = Vec::with_capacity(ranges.len());
        for &(lo, hi) in ranges {
            out.push(self.sample_inner(lo, hi, n).await?);
        }
        Ok(out)
    }

    fn binds(&self, q: GuardedQuery, lo: i64, hi: i64) -> GuardedQuery {
        match self.axis.kind {
            AxisKind::Timestamp => q.bind(ts_bind(lo)).bind(ts_bind(hi)),
            AxisKind::Uuidv7 => {
                q.bind(uuidv7_lower_bound(lo.div_euclid(1000)))
                    .bind(uuidv7_lower_bound(
                        hi.div_euclid(1000) + i64::from(hi.rem_euclid(1000) != 0),
                    ))
            }
            AxisKind::Serial => q.bind(lo).bind(hi),
        }
    }

    async fn one_axis(&mut self, sql: String) -> Result<Option<i64>, ErasError> {
        let q = GuardedQuery::new("eras.minmax", sql)?;
        let mut tx = self.pool.begin().await?;
        let row = tx.fetch_optional(&q).await?;
        tx.finish().await?;
        self.queries += 1;
        Ok(match row {
            None => None,
            Some(r) => match self.axis.kind {
                AxisKind::Uuidv7 => r
                    .try_get::<Option<String>, _>(0)
                    .ok()
                    .flatten()
                    .and_then(|s| uuidv7_millis(&s).map(|m| m * 1000)),
                _ => r.try_get::<Option<i64>, _>(0).ok().flatten(),
            },
        })
    }

    async fn plan_inner(&mut self, target: usize) -> Result<Plan, ErasError> {
        let (Some(min), Some(max)) = (
            self.one_axis(self.sql.min.clone()).await?,
            self.one_axis(self.sql.max.clone()).await?,
        ) else {
            return Ok(Plan {
                bounds: Vec::new(),
                from_stats: false,
                notes: vec!["no rows with a non-null axis value".into()],
            });
        };
        let end = max.saturating_add(1);
        let mut notes = Vec::new();
        // Histogram bounds (equi-depth, from the last ANALYZE).
        let q = GuardedQuery::new("eras.histogram", self.sql.histogram.clone())?
            .bind(self.schema.clone())
            .bind(self.table.clone())
            .bind(self.axis.column.clone());
        let mut tx = self.pool.begin().await?;
        let hb: Option<String> = tx
            .fetch_optional(&q)
            .await?
            .and_then(|r| r.try_get::<Option<String>, _>(0).ok().flatten());
        tx.finish().await?;
        self.queries += 1;
        let mut base: Vec<i64> = hb
            .map(|s| {
                parse_array_literal(&s)
                    .iter()
                    .filter_map(|v| axis_from_text(self.axis.kind, v))
                    .collect()
            })
            .unwrap_or_default();
        base.retain(|v| *v > min && *v < end);
        base.sort_unstable();
        base.dedup();
        let from_stats = base.len() >= 2;
        let mut anchors = vec![min];
        anchors.extend(base);
        anchors.push(end);
        if from_stats {
            notes.push("window plan from pg_stats histogram bounds (as fresh as the last ANALYZE); outer windows extended to the current min/max".into());
        } else {
            notes.push("no pg_stats histogram for the axis: windows split the min–max range evenly, so row counts per window can be uneven".into());
        }
        let buckets = anchors.len() - 1;
        let per = target.div_ceil(buckets).max(1);
        let mut bounds = Vec::with_capacity(buckets * per + 1);
        for w in anchors.windows(2) {
            for (a, _) in crate::scan::sub_ranges(w[0], w[1], per) {
                if bounds.last() != Some(&a) {
                    bounds.push(a);
                }
            }
        }
        bounds.push(end);
        Ok(Plan {
            bounds,
            from_stats,
            notes,
        })
    }

    async fn sample_inner(
        &mut self,
        lo: i64,
        hi: i64,
        n: usize,
    ) -> Result<Vec<SampleRow>, ErasError> {
        let q = self
            .binds(
                GuardedQuery::new("eras.sample", self.sql.sample.clone())?,
                lo,
                hi,
            )
            .bind(n as i64);
        self.check_cost(lo, hi, n).await?;
        let mut tx = self.pool.begin().await?;
        let rows = tx.fetch_all(&q).await?;
        tx.finish().await?;
        self.queries += 1;
        Ok(rows.iter().filter_map(|r| self.decode(r, 0)).collect())
    }
}

impl TableSource for PgTableSource<'_> {
    fn specs(&self) -> &[ColumnSpec] {
        &self.specs
    }

    fn row_estimate(&self) -> Option<f64> {
        (self.row_estimate > 0.0).then_some(self.row_estimate)
    }

    fn plan(&mut self, target: usize) -> BoxFut<'_, Result<Plan, ErasError>> {
        Box::pin(self.plan_inner(target))
    }

    fn sample(
        &mut self,
        lo: i64,
        hi: i64,
        n: usize,
    ) -> BoxFut<'_, Result<Vec<SampleRow>, ErasError>> {
        Box::pin(self.sample_inner(lo, hi, n))
    }

    fn sample_many<'a>(
        &'a mut self,
        ranges: &'a [(i64, i64)],
        n: usize,
    ) -> BoxFut<'a, Result<Vec<Vec<SampleRow>>, ErasError>> {
        Box::pin(self.sample_batch_inner(ranges, n))
    }
}

/// Check whether a UUID primary key holds version-7 values (20 smallest keys).
pub async fn uuid_pk_is_v7(pool: &ReadOnlyPool, t: &Table) -> Result<Option<bool>, ErasError> {
    let [pk] = t.primary_key.as_slice() else {
        return Ok(None);
    };
    if !t
        .columns
        .iter()
        .any(|c| &c.name == pk && c.data_type == "uuid")
    {
        return Ok(None);
    }
    let sql = format!(
        "SELECT {}::text AS id FROM {}.{} ORDER BY {} LIMIT 20",
        ident(pk),
        ident(&t.schema),
        ident(&t.name),
        ident(pk)
    );
    let q = GuardedQuery::new("eras.uuid_version", sql)?;
    let mut tx = pool.begin().await?;
    let rows = tx.fetch_all(&q).await?;
    tx.finish().await?;
    let ids: Vec<String> = rows
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .collect();
    Ok((!ids.is_empty()).then(|| ids.iter().all(|s| uuidv7_millis(s).is_some())))
}

/// The query behind [`reveal_values`]: the most common values of one column
/// among the rows of one axis range (`$1`/`$2` bounds, `$3` rows looked at).
pub fn reveal_sql(schema: &str, table: &str, axis: &Axis, spec: &ColumnSpec) -> String {
    format!(
        "SELECT s.v, count(*)::bigint AS n FROM (SELECT {} AS v FROM {}.{} WHERE {} ORDER BY {} LIMIT $3) AS s \
         WHERE s.v IS NOT NULL GROUP BY s.v ORDER BY n DESC LIMIT 2000",
        value_select(spec),
        ident(schema),
        ident(table),
        axis_filter(axis),
        ident(&axis.column)
    )
}

/// Live lookup of the real values behind value hashes (`#xxxxxxxx` labels),
/// for display only: reads the most common values of `spec` in each axis
/// range, hashes them with the scan's key, and returns those whose label is
/// wanted. Nothing is stored. With a different key nothing matches.
pub async fn reveal_values(
    pool: &ReadOnlyPool,
    (schema, table): (&str, &str),
    axis: &Axis,
    spec: &ColumnSpec,
    ranges: &[(i64, i64)],
    hasher: &crate::ValueHasher,
    wanted: &[String],
) -> Result<std::collections::HashMap<String, String>, ErasError> {
    let mut out = std::collections::HashMap::new();
    let sql = reveal_sql(schema, table, axis, spec);
    for &(lo, hi) in ranges.iter().take(6) {
        if out.len() == wanted.len() {
            break;
        }
        let q = GuardedQuery::new("eras.reveal", sql.clone())?;
        let q = match axis.kind {
            AxisKind::Timestamp => q.bind(ts_bind(lo)).bind(ts_bind(hi)),
            AxisKind::Uuidv7 => {
                q.bind(uuidv7_lower_bound(lo.div_euclid(1000)))
                    .bind(uuidv7_lower_bound(
                        hi.div_euclid(1000) + i64::from(hi.rem_euclid(1000) != 0),
                    ))
            }
            AxisKind::Serial => q.bind(lo).bind(hi),
        }
        .bind(5000_i64);
        let mut tx = pool.begin().await?;
        let rows = tx.fetch_all(&q).await?;
        tx.finish().await?;
        for r in rows {
            let Ok(Some(v)) = r.try_get::<Option<String>, _>(0) else {
                continue;
            };
            let t = crate::summary::truncate_chars(&v, MAX_VALUE_CHARS);
            let label = crate::hash::label(hasher.hash(t));
            if wanted.contains(&label) {
                out.entry(label).or_insert_with(|| t.to_owned());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axis::AxisKind;

    fn axis(kind: AxisKind, col: &str) -> Axis {
        Axis {
            column: col.into(),
            kind,
            reasons: vec![],
            indexed: true,
            user_selected: false,
        }
    }

    #[test]
    fn every_generated_statement_passes_the_guard() {
        let specs = vec![
            ColumnSpec {
                name: "status".into(),
                kind: ColKind::Text,
            },
            ColumnSpec {
                name: "amount".into(),
                kind: ColKind::Numeric,
            },
            ColumnSpec {
                name: "payload".into(),
                kind: ColKind::Json,
            },
            ColumnSpec {
                name: "we\"ird col".into(),
                kind: ColKind::Other,
            },
        ];
        for a in [
            axis(AxisKind::Timestamp, "created_at"),
            axis(AxisKind::Uuidv7, "id"),
            axis(AxisKind::Serial, "id"),
        ] {
            let s = build_sql("shop", "orders", &a, &specs);
            let reveal: Vec<String> = specs
                .iter()
                .map(|c| reveal_sql("shop", "orders", &a, c))
                .collect();
            for sql in [&s.sample, &s.sample_batch, &s.min, &s.max, &s.histogram]
                .into_iter()
                .chain(reveal.iter())
            {
                let q =
                    GuardedQuery::new("t", sql.clone()).unwrap_or_else(|e| panic!("{sql}: {e}"));
                q.explain().unwrap_or_else(|e| panic!("explain {sql}: {e}"));
            }
        }
    }

    #[test]
    fn array_literal_and_binds() {
        assert_eq!(
            parse_array_literal(r#"{"2019-01-01 00:00:00+00","2020-05-01 12:00:00+00"}"#),
            vec!["2019-01-01 00:00:00+00", "2020-05-01 12:00:00+00"]
        );
        assert_eq!(parse_array_literal("{1,2,3}"), vec!["1", "2", "3"]);
        assert_eq!(parse_array_literal("{}"), Vec::<String>::new());
        assert_eq!(ts_bind(1_500_000), "1970-01-01T00:00:01.500000Z");
        assert_eq!(ident("a\"b"), "\"a\"\"b\"");
    }
}
