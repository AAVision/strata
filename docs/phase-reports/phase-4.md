# Phase 4 report: Séance (database only)

Date: 2026-12-06.

## What was built

| Item | Where |
|---|---|
| Row fetch by (composite) primary key with xmin and age(xmin); keys bound as text and cast to the catalog type so the PK index is used (unusual type strings fall back to a text comparison and say so) | `crates/seance/src/sql.rs`, `lib.rs` |
| Display masking: sensitive column names fully masked, other values through the evidence-sources redactor; single-field `reveal` fetched live, never stored | `mask.rs`, `reveal()` |
| xmin reliability: HORIZON_OLD (age beyond the table's frozen age), BULK_LOADED (≥ 90% of ~200 PK neighbours share the xmin), REWRITTEN_POSSIBLE (≤ 3 distinct xmins), USABLE | `logic.rs` |
| Commit timestamp via `pg_xact_commit_timestamp(xmin)` only when `track_commit_timestamp = on`; errors and NULLs reported as unavailable | `lib.rs` |
| Declared FK parents (missing parent = OBSERVED, NOT VALID noted); declared children only through an index (else "not checked"); implicit `<table>_id` links as INFERRED; max 20 child tables, 50 rows each, truncation reported | `lib.rs` |
| Transaction mates among already-fetched linked rows only (no xmin scans); suppressed unless xmin is usable | `lib.rs` |
| Partial-write suspicion: peers = PK neighbours; per child table the peer completion rate and Wilson lower bound; claim only when LB ≥ 0.95, ≥ 50 peers and this row lacks children; EXPLAIN cost guard on peer queries | `logic.rs`, `lib.rs` |
| Era membership from the latest saved era report: side of each boundary, and whether the row carries a before-only/after-only category (same keyed hashes) → follows / violates | `lib.rs`, `logic.rs` |
| Timeline (axis value, commit time, linked rows' axis times, era boundaries), claims (RowBiographyEvent), limits | `lib.rs` |
| CLI `stratadb seance NAME schema.table PK… [--json]`; desktop commands `seance_tables`, `seance_summon`, `seance_reveal`; Séance tab with masked row, reveal, timeline, SVG satellite graph, claims, not-checked, siblings, eras, limits | `crates/cli/src/seance.rs`, `apps/desktop/src-tauri/src/seance.rs`, `src/features/seance/` |

## Verification I ran

| Check | Result |
|---|---|
| clippy (seance, cli, desktop backend) | clean |
| Séance unit tests | 8 passed: every statement passes the SQL guard for bigint, uuid, text, numeric(12,2), varchar(20), timestamptz and a quoted enum key; unsafe type strings fall back to text; xmin classes; Wilson bound against reference values; sibling rule (95/100 raw does **not** trigger); era side/convention rules; masking (`zip` and `shipped_at` are not "ip") |
| Frontend | typecheck, lint, build clean; 15 tests (1 new: satellite layout) |

## Not verified / limits

- **Never run against PostgreSQL** (your instruction), so the 2 s p95 latency target is unmeasured. TESTING.md §4.4a.
- The UI was not driven: it needs a database session (there is no in-memory Séance).
- Satellites are hand-drawn SVG, not XYFlow as the roadmap said: no new dependency, enough for ≤ 20 tables × 4 rows. Revisit if interactive dragging is wanted.
- Peers are PK neighbours, a proxy for "same era, near the same axis position" (§4). For random keys (UUIDv4) neighbours are not time neighbours; the design's axis-based peer sampling is not implemented.
- Implicit parent links (`x_id` → table `xs`) are not implemented, only implicit children.
- No caching (§5): each summon re-reads the catalog (5 queries) and the row.
- Evidence events (log lines mentioning this row) come with Phase 5e.
