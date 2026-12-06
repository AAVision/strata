# StrataDB architecture

Status: Phase 0 draft for review. No feature code exists yet.

## 1. What the system is

StrataDB is a local-first desktop app and CLI. It reads a PostgreSQL database plus optional external evidence such as log files, CloudWatch, Grafana/Loki and OpenTelemetry. From that it produces two things:

- **Dig Site:** per-table *eras* (ranges along an ordering axis where data conventions changed), plus cross-table *faults*.
- **Séance:** an evidence-based biography of a single row.

Every statement the system makes is a **Claim**. Each Claim carries a status (`OBSERVED` or `INFERRED`), a confidence, and the evidence behind it (see `evidence-model.md`).

## 2. Process model

```text
┌──────────────────────────── one OS process ─────────────────────────────┐
│                                                                         │
│  Tauri 2 webview (React/TS)          or          stratadb CLI (clap)     │
│        │  invoke / Channel<T>                          │                │
│        ▼                                               ▼                │
│  ┌──────────────────────────── engine (library crates) ───────────────┐ │
│  │  JobManager: bounded task pool, CancellationToken, progress events  │ │
│  │                                                                     │ │
│  │  profiler ──► eras ──┐        seance ◄── pg-connector               │ │
│  │      ▲               ├──► store (SQLite, single writer thread)      │ │
│  │  pg-connector        │        ▲                                     │ │
│  │                      │        │                                     │ │
│  │  evidence-sources ◄── source-files / -cloudwatch / -grafana / -otel │ │
│  │      │                                                              │ │
│  │      └──► incidents ──► correlation (Phase 5e)                      │ │
│  └─────────────────────────────────────────────────────────────────────┘ │
└──────────────┬───────────────────────────────┬──────────────────────────┘
               │ read-only SQL (SQLx)          │ read-only HTTPS APIs / files
               ▼                               ▼
        Target PostgreSQL            CloudWatch · Grafana · Loki · OTLP files
```

Decisions (see `decisions/`):

- The engine is an in-process Rust library with no sidecar, daemon or microservices (ADR-0002). The CLI and the desktop app are two thin front ends over the same crates.
- Long work runs as **jobs**. A job has an id, a `CancellationToken`, a bounded memory grant (see `performance.md`) and a progress stream. Tauri forwards progress over `tauri::ipc::Channel`, and the CLI prints it to stderr.
- The frontend never receives raw rows for the canvas. It receives pre-aggregated, size-capped summaries only (see §5).

## 3. Crate map and dependency direction

Crates are created only when their phase starts. Arrows point from a crate to what it depends on.

| Crate | Phase | Depends on | Responsibility |
|---|---|---|---|
| `core` | 1 | – | IDs, `Claim`, `Evidence`, `Confidence`, `Status`, error types, redaction primitives, memory-budget types |
| `pg-connector` | 1 | core | Read-only connection pool, session hardening, SQL guard, EXPLAIN cost guard, safety report (`doctor`) |
| `store` | 1 | core | Local SQLite (WAL), migrations, single-writer actor, typed repositories |
| `profiler` | 1 (schema) / 2 (signatures) | core, pg-connector | Schema discovery, axis selection, windowing, column signatures, sketches |
| `eras` | 2 | core, profiler, store | Change-point detection, boundary refinement, cross-table faults, ground-truth evaluation |
| `report` (module of `cli` at first) | 2 | core, store | JSON and self-contained HTML reports |
| `seance` | 4 | core, pg-connector, store, eras | Row biography: FK graph, xmin analysis, transaction mates, partial-write suspicion |
| `evidence-sources` (built) | 5a | – | `EvidenceSource` trait, `EvidenceEvent`, field mapping, ID extraction, common filter, contract test suite |
| `source-files` | 5a | evidence-sources | Files, globs, rotation, gzip, tail, multi-line joining, format parsers |
| `incidents` (built) | 5a | evidence-sources | Fingerprinting and incident grouping |
| `source-cloudwatch` (built) | 5b | evidence-sources | AWS SDK adapter (behind a cargo feature) |
| `source-grafana` | 5c | evidence-sources | Grafana `/api/ds/query` and direct Loki |
| `source-otel` | 5d | evidence-sources | OTLP JSON/NDJSON import, localhost receiver (off by default) |
| `correlate` (proposed new crate, Phase 5e) | 5e | core, evidence-sources, seance, eras, store | Event↔row and event↔era linking |
| `cli` | 1 | everything enabled | `stratadb` binary |
| `apps/desktop/src-tauri` | 3 | everything enabled | Tauri commands that call the engine |

**Proposed structural change:** a `correlate` crate that is not in the brief's tree. Correlation depends on both `seance` and the evidence crates. Putting it inside either one would create a dependency cycle or bloat that crate. It is created only in Phase 5e.

The CloudWatch viewer was built ahead of Phase 2 at the maintainer's request (after the desktop shell). `fixtures/cw-mock` (`stratadb-cw-mock`) is a local fake CloudWatch endpoint with synthetic logs for testing.

Package names carry a `stratadb-` prefix (`crates/core` is the package `stratadb-core`), because a crate named `core` would shadow Rust's own `core`. The fixture generator is the package `stratadb-fixtures` in `fixtures/generator`, and the benchmark harness is `stratadb-bench` in `benches/harness`.

Rules:
- Every crate has `#![forbid(unsafe_code)]`. Dependencies may contain `unsafe` (std, tokio, rusqlite's bundled SQLite and others do). That is unavoidable and is covered by `cargo deny` and `cargo audit`, not by Miri.
- Adapters with heavy dependencies (the AWS SDK above all) sit behind cargo features (`source-cloudwatch`, `source-grafana`, `source-otel`), so contributors can build the core quickly (ADR-0010).
- No crate below `cli` or the desktop app reads environment variables or config files directly. Configuration is passed in as typed structs, which keeps the crates testable.

## 4. Data flow: era scan (Phase 2)

```text
pg_catalog + pg_stats ──► axis selection (claim: which axis and why)
        │
        ▼
window plan (from pg_stats histogram_bounds or keyset probes; no full scan)
        │
        ▼
for each window (bounded concurrency, one short READ ONLY txn each):
   aggregate query pushed to Postgres where possible
   + bounded sampled row stream for signatures Postgres can't compute
        │
        ▼
per-column WindowSummary (fixed-size, ~0.5 KB/column/window) ──► store
        │       (full sketches are dropped when the window finishes)
        ▼
per-column change-point detection reading summaries back from SQLite
        │
        ▼
candidate boundaries ──► targeted refinement queries (bisection) ──► boundaries
        │
        ▼
cross-table fault clustering ──► report / Dig Site summary
```

Scans are resumable. The window plan and the per-window completion state are persisted, and a restarted scan skips completed windows whose fingerprint still matches (see `local-store.md`).

## 5. Data flow: Dig Site to the frontend

Rust produces a `StrataSummary` per table:

```text
StrataSummary {
  table, axis: AxisChoice (with its Claim),
  extent: { lo, hi, row_estimate },
  bands: [ { lo, hi, era_id, row_estimate } ]   // ≤ 512 per table; LOD-merged
  boundaries: [ { lo, hi, confidence, band: High|Medium|Low, columns: [..] } ],
  fossils: [ { at, kind, claim_id } ]          // point anomalies, capped at 1000
  faults: [ fault_id ]
}
```

Size target: under 256 KB per table and under 4 MB per session. The frontend asks for detail tiles (`get_strata_tile(table, lo, hi, lod)`) when the user zooms, so the canvas never holds more than the viewport needs. Raw values never cross IPC for the canvas. The evidence panel requests specific Claims by id, and those carry aggregates only. Category labels shown in before/after summaries follow ADR-0004.

## 6. Data flow: Séance (Phase 4) and evidence (Phase 5)

```text
(table, pk) ──► fetch row by PK (index) ──► mask sensitive fields for display
           ├──► era membership (from stored eras + this row's axis value)
           ├──► FK neighbors (pg_constraint; only via indexed FK columns)
           ├──► xmin + reliability classification ──► transaction mates (FK-linked only)
           ├──► partial-write check vs. peer "transaction shapes"
           ├──► commit timestamp (if track_commit_timestamp)
           └──► evidence events whose extracted IDs match this row's IDs (5e)
                                        │
                                        ▼
                         Biography { claims[], timeline[], limits[] }
```

The row's raw values live only in memory for the duration of the request and are sent to the UI masked. The store caches only the structure: identifiers, claim kinds, confidences and evidence references.

## 7. Cross-cutting concerns

| Concern | Where | Doc |
|---|---|---|
| Read-only guarantees | `pg-connector`, adapters | `security.md` |
| Claims and confidence | `core` | `evidence-model.md` |
| Memory budgets and backpressure | `core::budget`, every pipeline | `performance.md` |
| Sampling and its bias | `profiler` | `sampling-and-signatures.md` |
| Ingestion, checkpoints, dedup | `evidence-sources`, adapters | `evidence-sources.md` |
| Local persistence | `store` | `local-store.md` |
| What the tool cannot know | everywhere, surfaced in the UI | `limits.md` |

## 8. Front-end architecture (Phase 3+)

Status: the desktop shell (connections by URL or fields, safety report, schema explorer, offline SQL guard) was built ahead of Phase 2 at the maintainer's request. The Dig Site canvas waits for the era engine.

- `apps/desktop/src-tauri` is a **separate Cargo workspace**, so engine builds (`cargo test --workspace` at the root) never need WebKitGTK or other webview libraries.
- Database URLs are parsed in Rust (`pg_connector::url`). The UI receives only a redacted preview. The `options=` URL parameter is rejected because it could override `default_transaction_read_only`.
- Commands (`src-tauri/src/commands.rs`): `app_info`, `preview_url`, `list_connections`, `save_connection`, `delete_connection`, `connect`, `disconnect`, `run_doctor`, `discover_schema`, `check_sql`. None returns passwords or row values.

- Tauri 2 with a minimal capability set: no `shell`, no broad `fs`, no `http` plugin. Strict CSP, no remote fonts or scripts, updater disabled.
- React + TS + Vite + Tailwind + shadcn/ui. XYFlow only in the Séance view.
- The Dig Site is a custom Canvas2D renderer with d3-scale for axes. We start with plain Canvas2D, because on WebKitGTK it is the most predictable path. PixiJS (WebGL) gets adopted only if a Phase 3 benchmark shows Canvas2D missing the 16 ms frame budget on the reference dataset (ADR-0009).
- Heavy client work (tile merging, filtering) runs in a Web Worker. Rendering is batched with `requestAnimationFrame`, filters are debounced, and every long list (log events, incidents, claims) is virtualized.
