# Performance budgets, memory model and benchmark plan

Every number below is a **target to benchmark, not a measurement**. No benchmarks have been run yet. Actual results will go in `docs/performance/<phase>-<date>.md`, each stating hardware, OS, toolchain, dataset, methodology and raw numbers.

**Who runs benchmarks:** Claude compiles every benchmark (`cargo bench --no-run`) and may run pure in-memory micro-benchmarks (no DB, no network). Benchmarks and memory profiles that need a database or an external service are run by you, following `TESTING.md` §4.6. Phase reports will say which numbers came from which run. Dataset `L` is not generated unless you decide to.

## 1. Budgets

| Budget | Target | Measured how | First phase |
|---|---|---|---|
| Scan peak RSS | ≤ 512 MB default (configurable), flat as input grows 10× | `getrusage(RUSAGE_SELF).ru_maxrss` from the harness, plus `/usr/bin/time -v` (Linux) / `-l` (macOS); dhat for heap breakdown | 1 (harness), 2 (scans) |
| Memory flatness | Peak RSS at 10× input ≤ 1.15 × peak at 1× | Same scan at datasets S and M | 2 |
| Profiling throughput | Report rows/s **per core** (sampled and exhaustive modes) and the share of time in Postgres vs. Rust | Harness timers + `pg_stat_statements` on the fixture DB | 2 |
| Log parsing throughput | Report MB/s **per core** per format (JSONL, logfmt, plain, syslog, regex, gz) | criterion with `Throughput::Bytes` | 5a |
| UI frame time | ≤ 16 ms per frame for filter, zoom and dig-line drag on the reference dataset | Performance API marks in a Playwright/tauri-driver run; WebKitGTK measured separately | 3 |
| Séance latency | ≤ 2 s on indexed lookups, p95 over 200 random rows | Harness | 4 |
| Cold start | ≤ 2 s to usable window on the reference machine | Timestamp from process start to first interactive paint event | 3 |
| Scale correctness | Correct results and flat memory on ≥ 100 GB tables and ≥ 100 M log events (synthetic) | Phase 6 soak runs | 6 |
| Regression guard | Fail if a tracked benchmark regresses > 10% (micro) / > 15% (macro) vs. the stored baseline | criterion baselines + a small compare script; CI file written, not executed remotely | 1 |

**Reference machine:** a maintainer-owned Apple Silicon laptop (arm64, macOS). Its exact specs are kept out of the repository, in the untracked file `.local/reference-machine.md` (gitignored). Published reports describe hardware only at that level: CPU architecture, core count used, and OS family. Dataset `L` (≈ 250 GB with indexes and WAL) is generated only in Phase 6, only if the maintainer decides to, and deleted afterwards. Results are always tagged with the machine they ran on. Numbers from one OS are never extrapolated to another.

## 2. Memory model

**Safe ≠ bounded.** Bounding memory is an explicit design property, enforced by these rules:

1. **Budget tree.** A job receives a `MemoryGrant` (default 512 MB total). The grant is split: DB pipeline 50%, ingestion 30%, store-writer buffers 10%, headroom 10%. Sub-grants are reserved before a buffer is allocated (e.g. a sketch, a batch), using approximate sizes, and released on drop. When a reservation fails, the job waits (backpressure) or degrades (smaller batch, fewer concurrent windows). It never allocates unbounded.
2. **Grants are accounting, not an allocator.** The RSS cap is not hard-enforced by Rust. It is verified by the flatness benchmarks and soak tests. A counting global allocator (dhat) is used in benchmark builds only.
3. **Bounded everything fed by external input:** channels (`tokio::sync::mpsc::channel(n)`, no `unbounded_channel` — enforced with a `clippy.toml` `disallowed-methods` entry), caches (LRU with entry and byte caps), maps keyed by external values (cap plus overflow bucket), `Vec`s from parsing (length caps).
4. **Per-pipeline worst cases:**

| Pipeline | Dominant memory | Bound |
|---|---|---|
| Era scan | active windows × columns × working sketches | concurrency (default 4) × C × ~100 KB → at C = 200: ≈ 80 MB |
| Window summaries | persisted, not in RAM | change-point detection loads one column at a time: W × 0.5 KB ≈ 1 MB |
| Pulled row samples | rows in flight | fetch size 1000 rows × row width cap (values truncated at 4 KB for signature purposes) |
| Log ingestion | batches in channels | 3 channels × 8 batches × ≤ 4 MB = 96 MB worst case |
| Multi-line joiner | open records | ≤ 256 KB per record, ≤ 64 open records (tail mode, per file) |
| gzip | decompressor + output buffer | streaming 64 KB buffers; total decompressed cap per file (default 20 GB) and ratio cap (default 200:1, warn then stop) |
| JSON parsing | parse tree | depth ≤ 64 parse / ≤ 16 kept; line ≤ 1 MB (longer lines truncated and flagged) |
| Incidents | incident table | ≤ 100k incidents × ~1 KB = 100 MB cap; overflow to a count-min "other" bucket |
| Frontend canvas | summaries | ≤ 256 KB per table, ≤ 4 MB per session |

## 3. Performance principles applied

- Push aggregation into Postgres (`sampling-and-signatures.md` §4). Rust pulls rows only for sketches Postgres can't produce cheaply.
- Bounded parallelism: Tokio for I/O, Rayon for CPU (parsing, fingerprinting), and a connection cap that protects production.
- Hot loops: reuse buffers, `memchr` for line splitting, `Cow<str>` / borrowed parsing, interned level and label strings, `ahash` for internal maps. `simd-json` is only adopted if criterion shows a measurable gain over `serde_json` on our fixtures (ADR to follow if so).
- SQLite: batched transactions in WAL mode, prepared statements cached, indexes created after bulk import where possible.
- Incremental rescans: window fingerprints let unchanged windows be skipped; checkpoints let ingestion resume.

## 4. Hostile input

These limits are defined in Phase 0 and fuzzed from Phase 5a:
huge lines (truncate at 1 MB), deep JSON (depth cap), enormous stack traces (2000 lines / 256 KB), zip bombs (decompressed-bytes and ratio caps), invalid UTF-8 (lossy decode, flagged), millions of distinct values (sketches + identifier-like classification), pathological regexes (user rules compiled with the `regex` crate: guaranteed linear time, size limit set).

## 5. Benchmark plan

| Suite | Tool | What | Phase |
|---|---|---|---|
| `bench-core` | criterion | Claim construction, keyed hashing, shape-class function, sketch update and merge per value | 1–2 |
| `bench-eras` | criterion | PELT, binary segmentation, KS, PSI on synthetic series (W = 100…2000) | 2 |
| `bench-scan` | custom harness binary | End-to-end scan against dockerized Postgres fixtures S/M: rows/s, queries issued, DB time vs. Rust time, peak RSS | 2 |
| `bench-parse` | criterion | Per-format parsing MB/s, multi-line joining, gz | 5a |
| `bench-ingest` | harness | File and mock-CloudWatch ingestion end to end, events/s, peak RSS, checkpoint overhead | 5a/5b |
| `bench-ui` | Playwright (web build) + tauri-driver (Linux/Windows) | Frame times for zoom, filter, drag | 3 |
| `soak` | harness | 24 h live-tail plus periodic queries; RSS sampled every minute; leak = positive slope beyond noise | 6 |

Profiling tools: `cargo flamegraph` (perf on Linux, dtrace on macOS), `tokio-console` (feature-gated), `dhat-rs` (feature-gated heap profiling), heaptrack (Linux), Instruments (macOS).

## 6. Reference datasets (synthetic, generated deterministically from a seed)

| Name | Database | Logs | Purpose |
|---|---|---|---|
| `XS` | 12 tables, ~100 k rows, < 100 MB | 100 k events | unit/integration tests, demo, CI |
| `S` | 12 tables, ~10 M rows, ~3 GB | 1 M events | Phase 2–5 benchmarks, ground-truth evaluation |
| `M` | 12 tables, ~100 M rows, ~30 GB | 10 M events | flatness (10× S), throughput |
| `L` | 3 wide tables, ≥ 100 GB total | 100 M events | Phase 6 scale and soak only |

All datasets contain the same injected defect families (`fixtures.md` will specify them in Phase 1). The generator streams rows into Postgres with `COPY`, which runs **only against the local fixture container**, never against a user database. Generator writes are on a separate code path that the read-only connector never links.

Disk and time: `L` needs ≈ 250 GB of free disk including indexes and WAL, and hours to generate. It's run only in Phase 6, on hardware you choose.
