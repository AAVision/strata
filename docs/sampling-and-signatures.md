# Ordering axis, sampling and column signatures

## 1. Ordering axis

Candidates are tried in priority order. The chosen axis is always recorded as a Claim, so it is never picked silently.

1. **User-selected column.** Status Observed: "the user chose X".
2. **Auto-detected created_at-like column.** A column becomes a candidate if it has a timestamp or date type and at least one of these:
   - a matching name (`created_at`, `created`, `inserted_at`, `date_created`, `creation_date`, `created_on`, `ts`, `timestamp`);
   - `DEFAULT now()` / `CURRENT_TIMESTAMP`;
   - a high absolute `pg_stats.correlation` (physical order agrees with value order, which is typical for insert-time columns).

   Candidates are ranked by a fixed rule table, with every rule hit listed as evidence. Columns named `updated_at`/`modified_at` are rejected as eras axes by default, because they reflect the last write rather than creation. They stay available if the user picks them.
3. **Primary-key order (fallback).**
   - `serial`/`identity`/`bigint` with a sequence default gives order only. Sequence caching, imports and manual IDs can break monotonicity, which is recorded as a caveat.
   - UUIDv7 (version nibble = 7 on a sampled check) carries a time decoded from its first 48 bits. The Claim says: "time as encoded by the ID generator", which is Inferred.
   - UUIDv4 or other random keys give **no usable axis**. The table is reported as "eras not computable without a time column", and nothing is guessed.

If the axis has no time meaning (serial order), the Dig Site shows positions, not dates, and the table can't join cross-table faults unless the user maps it to time.

## 2. Windowing

The goal is a few hundred windows per table without a full scan.

1. **Window plan from statistics.** If the axis column has `pg_stats.histogram_bounds`, those (about 100 equi-depth buckets at the default statistics target) define the initial windows at zero scan cost. The plan records that statistics are approximate and as fresh as the last `ANALYZE` (from `pg_stat_user_tables.last_analyze/last_autoanalyze`).
2. **Otherwise**, keyset probes take `min`/`max` (index-backed if the axis is indexed) and split the range evenly. That may give uneven row counts, which is recorded.
3. The default window count is `min(256, rows_estimate / min_rows_per_window)`, configurable, with a hard cap of 2000.

## 3. Sampling modes

| Mode | How | Cost | Bias (documented in reports) |
|---|---|---|---|
| `sampled` (default) | Each window is split into `m` sub-ranges (default 8). From each, the first `n/m` rows are taken with an index range scan: `WHERE axis >= $lo AND axis < $hi ORDER BY axis LIMIT $k` | O(windows × m) index probes | Rows near sub-range starts are over-represented. Within very dense timestamps (bulk inserts with identical `now()`) samples cluster. Requires an index on the axis |
| `tablesample` (fallback when the axis has no index) | `TABLESAMPLE SYSTEM (p) REPEATABLE (seed)`, then bucket rows into windows locally by axis value, using bounded per-window reservoirs | Reads about p% of blocks | Block-level sampling: rows in the same page are correlated, and page order correlates with insert time, so clustered conventions can be over- or under-sampled. Effective sample size is lower than the row count suggests. We report a design-effect estimate |
| `exhaustive` (opt-in per table) | Keyset pagination over the full table in axis or PK order, rate-limited (rows/s cap) | Full read, spread over time | None from sampling. Snapshot drift between pages (see below) |

`TABLESAMPLE BERNOULLI` is not offered as a default: it still reads every block, so it costs nearly as much I/O as exhaustive mode while giving worse results.

**Snapshot drift:** each window is its own short READ ONLY transaction (ADR-0011), so rows inserted, updated or deleted during a scan can appear inconsistently across windows. For archaeology on mostly-historical data this is acceptable, and it is recorded as a caveat on every scan.

## 4. Push-down vs. pull

The rule is to compute in Postgres when the result is small and the computation is index-friendly, and to pull a bounded sample otherwise.

| Signature | Push-down form | Pulled? |
|---|---|---|
| Null rate | `count(*) FILTER (WHERE col IS NULL)` over the sampled set | no |
| Shape class | `translate(col, '0123456789abc…XYZ', '9999999999aaa…AAA')` truncated to 32 chars, then `GROUP BY` shape `ORDER BY count DESC LIMIT 16` | no; only shapes leave the DB |
| Length stats | `min/max/avg(length(col))`, `percentile_disc` on the sampled set | no |
| Whitespace and encoding traits | `count(*) FILTER (WHERE col <> btrim(col))`, `col ~ '[^\x01-\x7F]'`, `col ~ '\s{2,}'`, `octet_length(col) <> length(col)` | no |
| Categorical frequencies | `GROUP BY col ORDER BY count DESC LIMIT 32`, plus `count(DISTINCT)` on the sample | values leave the DB transiently and are hashed before storage (ADR-0004) |
| Numeric distribution | Pulled sample into t-digest, plus scale features: fraction of integers, fraction divisible by 100, decimal places, magnitude (log10) histogram | yes, bounded |
| JSON key sets and types | `jsonb_object_keys` and `jsonb_typeof` per top-level key, grouped; nested paths to depth 3 via a bounded recursive CTE | no |

Every query passes the SQL guard and the EXPLAIN cost guard (`security.md` §2–3).

## 5. Per-window summary (persisted) vs. working sketches (transient)

While a window is processed, working sketches have bounded size:

| Sketch | Parameters | Size | Error bound |
|---|---|---|---|
| HyperLogLog (distinct count) | p = 14 | ≈ 16 KB | ≈ 0.81% relative standard error |
| SpaceSaving top-K | k = 256 | ≈ 10 KB | frequency overestimate ≤ N/k |
| Count-Min (only when exact top-K is insufficient) | ε = 0.001, δ = 0.01 → 2719 × 5 | ≈ 54 KB | overestimate ≤ εN with probability 1−δ |
| t-digest | compression 100 | ≈ 2–5 KB | quantile error smallest at the tails; reported as an approximation |
| Reservoir (numeric KS input) | 2048 values | 16 KB | exact sampling probability n/N |

When the window finishes, it is reduced to a fixed **WindowSummary** of about 0.5 KB per column: null rate, distinct estimate, top-16 keyed value hashes with counts, top-8 shape classes with counts, 9 quantiles plus scale features, a JSON keyset digest (sorted key-path hashes, top 32) and whitespace/encoding counters. The working sketches are then freed. That keeps memory O(columns × concurrency) instead of O(columns × windows), as detailed in `performance.md` §2.

## 6. Cardinality explosion

Columns whose distinct estimate exceeds `max(1000, 0.5 × sampled rows)` are classified as **identifier-like** or **free text**. For these, value-set comparison is turned off. Only shape, length, null and encoding signatures run, so a UUID column never produces "millions of new values" boundaries. The classification is itself a Claim.
