# Séance design (Phase 4 target; evidence events in Phase 5e)

## 1. Inputs and output

The input is `(schema.table, pk)`, with composite keys supported. The output is a `Biography { row_masked, claims[], timeline[], limits[], stats }`.

## 2. Steps and what each can honestly claim

| Step | Query shape | Claim status | Notes |
|---|---|---|---|
| Fetch row | `SELECT *, xmin::text::bigint FROM t WHERE pk = $1` (PK index) | Observed | Masked for display. Never persisted |
| Era membership | none; uses stored eras + the row's axis value | Inferred | For each boundary column: whether the row follows the before or after convention, or violates both |
| FK parents | `pg_constraint` + PK lookup per parent | Observed | "Missing parent" for a declared FK with no parent row is Observed (only possible if constraints were added NOT VALID, deferred, or dropped/re-added) |
| FK children | Lookup on child FK column **only if an index exists**, `LIMIT` per child table | Observed | Unindexed: reported as "not checked" |
| Implicit FKs | Column named `<table>_id` with a matching type, no constraint | Inferred | Lookups are guarded the same way |
| Transaction mates | For FK-linked rows already fetched: compare xmin. Optionally a bounded scan of PK-neighbour ranges in FK-linked tables | Inferred | Never a full-table `WHERE xmin = …` scan, because xmin is not indexed |
| Partial-write suspicion | See §4 | Inferred | |
| Commit timestamp | `pg_xact_commit_timestamp(xmin)` if `track_commit_timestamp = on` | Observed (when returned) | Errors and NULLs are caught and reported as unavailable |
| Evidence events | Store lookup of extracted IDs matching this row's PK/FK values | Observed (ID match) / Inferred (time) | Phase 5e |

## 3. xmin reliability classification

xmin is the XID of the transaction that wrote **this tuple version**. After an UPDATE, that is the updater, not the inserter. Every transaction-mate claim carries this caveat.

Each row is classified as one of:

| Class | Rule | Effect |
|---|---|---|
| `HORIZON_OLD` | `age(xmin) > age(pg_class.relfrozenxid)` for the table. The tuple is older than the table's frozen horizon, so it is frozen, and its 32-bit XID value may have been reused since (wraparound) | Transaction-mate claims disabled. Commit timestamp normally unavailable |
| `BULK_LOADED` | The xmin is shared by more rows than `bulk_threshold` (default 1000) within the probed neighbourhood, typical of `COPY`, `pg_restore` or a migration backfill | Mates suppressed. Reported as "bulk write signature" |
| `REWRITTEN_POSSIBLE` | The table shows signs of rewrite or restore (very few distinct xmins across a large sample) | Confidence reduced |
| `USABLE` | Otherwise | Normal |

Per-table, the reliability report lists which axis ranges fall into each class. It is computed from a sample of `(axis, xmin)` pairs, with no full scan. The classification rules are validated in prototype P2 (`prototypes.md`) before Phase 4 builds on them.

## 4. Partial-write suspicion

1. Define the **transaction shape** of a parent row as the set of child tables (via FK) that have at least one row referencing it.
2. Sample peers: rows of the same table, in the same era, near the same axis position (bounded sample, default 500).
3. For each child table, compute the peer completion rate with its Wilson lower bound.
4. If this row lacks a child table that peers have at rate ≥ 0.95 (lower bound), emit "Expected sibling missing" (Inferred), with the peer rate, sample size and the era as evidence.
5. No claim is made when the peer sample is below 50 or the era is mixed.

## 5. Caching

The cache key is `(connection_fingerprint, table, pk_hash, schema_version_hash)`. The cache holds claims without raw values, plus the row's identifier and xmin. The TTL is configurable. Cached claims are re-validated when the row's xmin changed.

## 6. Budgets

The target is under 2 s for a biography on indexed lookups, on the reference dataset. Per step there is `statement_timeout` 5 s, at most 20 child tables, 50 rows per child table and 200 neighbourhood rows for transaction mates. Hitting a limit produces a "truncated" caveat, never a silent cut.
