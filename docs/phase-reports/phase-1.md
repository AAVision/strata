# Phase 1 report: Foundation

Date: 2026-12-06. Status: **complete, pending your manual checks** (TESTING.md §4).

## What was built

| Item | Where | Notes |
|---|---|---|
| Cargo workspace | `Cargo.toml` | edition 2024, `unsafe_code = "forbid"` workspace-wide, plus `#![forbid(unsafe_code)]` in every crate root; clippy bans unbounded channels |
| Core types | `crates/core` (`stratadb-core`) | `Claim` (OBSERVED/INFERRED), `Confidence` + band, `Evidence`, caveat codes. A claim without evidence, or an OBSERVED claim resting only on absence, cannot be constructed. Templates are checked for causal words |
| Read-only connector | `crates/pg-connector` | Layer 2: startup `default_transaction_read_only=on` + timeouts, verified after connect. Layer 3: `BEGIN … READ ONLY` + `SET LOCAL` timeouts, ROLLBACK at the end. Layer 4: parser-based SQL guard with function allow-list. `GuardedQuery` is the only way to run SQL. EXPLAIN cost guard. `doctor` safety report |
| Local store | `crates/store` | rusqlite (bundled SQLite), WAL, single writer thread with bounded queue, one savepoint per job, replies only after commit, read-only reader connections, forward-only migrations, refuses newer schemas |
| Schema discovery | `crates/profiler` | 5 catalog queries in one read-only transaction; no locks on user tables (sizes from `relpages`); FK supporting-index detection; structural catalog hash; OBSERVED claims |
| CLI | `crates/cli` (binary `stratadb`) | `conn add/list/remove` (password → OS keychain; nothing written to disk if no keychain), `doctor`, `schema`, `guard` (offline), `store-path` |
| Fixture generator | `fixtures/generator` (`stratadb-fixtures`) | Deterministic `shop` schema, 7 tables, 11 injected defects + 1 cross-table fault + 1 control table, `ground_truth.json`. Refuses non-local hosts and DB names not starting with `stratadb_fixture`. Kept separate from the read-only connector |
| Docker compose | `fixtures/docker-compose.yml` | PG 16 on 127.0.0.1:54329; PG 14/15/17/18 under `--profile all`; read-only role init script |
| Benchmark harness | `benches/harness` (`stratadb-bench`), `crates/*/benches` | criterion micro-benchmarks; `store-insert` macro benchmark; `compare` regression check |
| Fuzz target | `fuzz/` | `sql_guard` (cargo-fuzz, nightly) |
| CI definitions | `ci/github-workflows/ci.yml`, `bench.yml`, `deny.toml` | marked **NOT YET EXECUTED ON A NATIVE RUNNER**. Staged outside `.github/` because the development environment can't write into that folder; copy them in with the command in `ci/github-workflows/README.md` |

## Verification I ran (Linux x86_64, Rust 1.97.0)

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | clean |
| `cargo build --workspace --all-targets --all-features` | success |
| `cargo test --workspace` | **58 passed, 0 failed, 5 ignored** (the 5 need PostgreSQL) |
| `cargo bench --workspace --bench '*'` | ran; numbers in `docs/performance/phase-1-2026-12-06.md` |
| `stratadb-bench store-insert` at 200k and 2M rows | ran; peak RSS flat at ~8.7 MiB |
| `stratadb-bench compare` | exercised on copied criterion results (exit 0) |
| `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok. `ctutils` was updated 0.4.2 → 0.4.4 to clear RUSTSEC-2026-0385 |
| `stratadb guard`, `conn add/list/remove` | exercised offline |
| `stratadb-fixtures --dry-run` | generated 238,269 rows in memory in ~0.2 s; ground truth checked |
| Generator safety refusal | `db.prod.example.com` and DB name `app` both refused before any connection |

## Not verified (honest gaps)

- **Nothing was run against PostgreSQL**, as you asked. The 5 integration tests, the fixture load, and `doctor`/`schema` against a live server are untested until you run TESTING.md §4. The SQL is written for PG 14–18 but hasn't executed anywhere.
- **macOS and Windows:** not built. The macOS keychain path (`keyring` crate) is untested.
- **Fuzzing:** the target exists but was not run (needs nightly + cargo-fuzz).
- **Miri:** not run.
- **`cargo audit`:** not run separately; `cargo deny check advisories` covers the same RustSec database.
- **MSRV:** `rust-version = "1.87"` is the floor the dependency tree allows; only 1.97 was tested.

## Deviations from the plan, and why

- Package names are `stratadb-*`: a crate named `core` would shadow Rust's `core`.
- Schema discovery lives in `profiler`, not `pg-connector` (matches the brief's tree; `pg-connector` stays a pure safety layer). `docs/architecture.md` updated.
- The SQL guard rejects `FOR NO KEY UPDATE` / `FOR KEY SHARE` as *unparseable* rather than as locking clauses: sqlparser 0.64 can't parse them. Rejection is the intended safe default for anything not understood.
- Table sizes use `relpages × block_size` instead of `pg_total_relation_size`, which takes a lock on each table.
- Database benchmarks are yours to run (your instruction); mine are pure in-memory or local SQLite only.

## Known limitations carried forward

- The guard checks function calls, not operators or casts. A user-defined operator or cast with side effects on the target database would not be caught by layer 4. Layers 2–3 still block writes.
- `doctor` samples at most 20 writable tables.
- Keyed hashing of values (ADR-0004) is not needed until Phase 2 and isn't implemented yet.

## Exact commands to verify

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
# then TESTING.md §4.1–4.3 against the local fixture database
```
