# Phase 2 report: era engine

Date: 2026-12-06.

## What was built

| Item | Where |
|---|---|
| Ordering axis choice (created-at rules, `updated_at` rejected, UUIDv7 decode, serial fallback, user override; reasons recorded as evidence) | `crates/eras/src/axis.rs` |
| Window summaries: keyed value hashes (BLAKE3, key in the OS keychain), shape classes, null/whitespace/encoding traits, numeric magnitude bins and means, JSON key paths (identifier-like names kept, others hashed). Transient labels are never serialized | `summary.rs`, `hash.rs`, `shape.rs` |
| Column classes: categorical / identifier-like / free text / JSON / constant / **sequential** (monotone ids and counters, whose magnitude drifts by design) | `features.rs` |
| Detector: per-feature local two-sample profile (PSI effect, G-test p-value), local maxima, gradual-transition widening, **ramp merging**, persistence filter (k windows per side), fossils | `detect.rs` |
| Multiple testing: Benjamini–Hochberg with `m` = every split and fossil position tested, not only the candidates | `stats.rs`, `table.rs` |
| Column changes merged into table boundaries; before/after shares; fixed-template notes ("÷100 scale shift candidate", "keys appearing: …"); confidence heuristic with published weights | `table.rs` |
| Refinement by bisection with small probes: exclusive-category evidence per row (two-sided or one-sided with an absence test at 0.1% error against a lower confidence bound of the evidence rate), aggregate classification otherwise; probe size derived from signal strength; refinement skipped when the signal is too weak | `scan.rs` |
| Cross-table faults with a chance model (`P = Σ n_a Π p_j`, observed span); weak co-occurrences reported separately | `fault.rs` |
| PostgreSQL source: min/max probes, `pg_stats` histogram plans, `left(col::text, …)` index range samples, one short READ ONLY transaction per query, EXPLAIN cost guard on the first sample of each table; tables without an index on the axis are skipped and say so | `pg.rs` |
| In-memory source + fixture loader (generator COPY output parsed into rows) for offline evaluation | `mem.rs`, `fixture.rs` |
| Report: JSON (with claims: EraAxis, EraBoundary, EraFossil, CrossTableFault) and self-contained HTML (CSP forbids scripts and remote loads) | `report.rs` |
| Evaluation against `ground_truth.json`: precision, recall, F1 per kind, localisation, interval containment, faults, control table | `eval.rs` |
| CLI: `stratadb eras NAME [--table] [--axis t=col] [--sensitivity] [--json] [--html]`, `stratadb eval --offline` / `--conn --truth` | `crates/cli/src/eras.rs` |
| Store migration 3 (`era_reports`), keychain-held value-hash key | `crates/store` |

## Verification I ran (Linux x86_64, Rust 1.97.0)

| Check | Result |
|---|---|
| `cargo clippy -D warnings` (eras, cli, store, core) | clean |
| Unit tests (eras) | 20 passed: chi-square and BH against reference values, detector cases (abrupt, gradual ramp, blip → fossil, two changes, stable series at every sensitivity), axis rules, UUIDv7, summaries never serialize raw values, **every generated SQL statement passes the SQL guard (and its EXPLAIN form)** |
| Integration test: XS fixture, seed 42, conservative | precision 1.00, recall 1.00, control table clean, fault found |
| Offline evaluation, 5 seeds × 3 sensitivities | 0 false positives in 15 runs; recall 1.00 in 10 runs, 0.89 in 5 (D6 missed); every found interval contains the truth; fault found 15/15. Details: `docs/performance/eras-eval-2026-12-06.md` |
| HTML report rendered in headless Chromium | checked visually; sample in `docs/screenshots/eras-report-sample.html` |

## Bugs found and fixed by running it

All against seed 42 first; the other seeds were run only afterwards.

- Precision 0.24 on the first run. Three causes: monotone id columns (`customer_id`, `order_id`) read as magnitude changes (now class *sequential*); random-token columns (`provider_ref`) produced shape noise from top-8 truncation (shape tests are skipped when more than 10% of rows fall outside the top shapes); Benjamini–Hochberg counted only candidates, a selection bias (now counts every position tested).
- A gradual ramp was reported as two abrupt boundaries at its ends; neighbouring changes moving the same category the same way with a monotone trend between them are now merged.
- Refinement flagged abrupt changes as gradual because NULL rows were classified as "after"; undefined rows are now skipped.
- Refinement moved past the true boundary in three ways: aggregate "before" probes jumped to the probe's end; probes with no evidence narrowed to their own span; absence of evidence was trusted at 1% error per probe (it happened once over ~30 decisions). Fixed with conservative steps, a "no information" outcome, and a 0.1% absence test against a lower bound of the evidence rate.

## Not verified / limits

- **No database run.** The PostgreSQL source compiles, its SQL passes the guard, and it shares the scan/refine code with the tested in-memory source, but it has not executed against PostgreSQL (your instruction). TESTING.md §4.4 and §4.6.
- **S and M sizes**: not run (offline mode holds rows in memory and accepts XS only). Throughput and memory flatness S vs. XS need the fixture DB.
- `tablesample` and `exhaustive` sampling modes are not implemented; tables whose axis has no index are skipped with a reason.
- Signatures are computed in Rust from a bounded pulled sample (`left(col::text, 257)`, JSON up to 8 KB), not pushed down into SQL as in `sampling-and-signatures.md` §4. Same bounds on memory, more bytes over the wire; push-down is an optimisation left for later.
- Live labels (ADR-0004 re-fetch) are not wired yet; reports show hashes for values.
- Confidence calibration: not measured (fixture boundaries are too few and too clean). The score stays labelled a heuristic.
- Not built on macOS or Windows.
