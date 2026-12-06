# Risk register

Likelihood (L) and impact (I) use the scale H/M/L.

| # | Risk | L | I | Mitigation | Phase |
|---|---|---|---|---|---|
| R1 | A read-only SELECT still harms prod: lock queue behind a migration, xmin horizon held, I/O spike | M | H | Short transactions, lock/statement/idle timeouts, EXPLAIN cost guard, connection cap 2, replica recommended (`security.md` §3) | 1 |
| R2 | The SQL guard is bypassed by a statement form we didn't anticipate | L | H | Function allow-list, parser-based guard, fuzzing, DB-level read-only layers independent of the guard | 1 |
| R3 | Era detection floods users with false boundaries | H | H | Conservative default, FDR control, persistence filter, identifier-like column exclusion, P1 exit criteria | 2 |
| R4 | Sampling bias hides or invents boundaries (clustered pages, bulk-insert timestamps) | M | M | Index-backed stratified default, documented bias, exhaustive mode, sampled-vs-exhaustive comparison in P1 | 2 |
| R5 | No usable ordering axis on many real tables (UUIDv4 PK, no timestamp) | M | M | Report "not computable" instead of guessing; allow user-chosen axis | 2 |
| R6 | xmin semantics are misunderstood (last writer, freezing, wraparound, restores) and produce false transaction mates | M | H | P2 prototype on real PG versions; reliability classes; claims always Inferred with caveats | 4 |
| R7 | FK child lookups trigger seq scans on large tables | M | H | Index check first; skip and report otherwise | 4 |
| R8 | "No raw values stored" conflicts with showing useful before/after vocabularies | H | M | ADR-0004: keyed hashes plus live re-fetch for display; optional per-column opt-in (needs your decision) | 2 |
| R9 | CloudWatch late arrivals cause silent loss | M | H | Adaptive overlap, eventId dedup, `PossibleGap` detection, late sweeps, P3 model-based tests | 5b |
| R10 | CloudWatch Insights cost surprises users | M | M | Upper-bound estimate shown before running; user-configurable price; local-filter warnings | 5b |
| R11 | AWS SDK compile time and binary size hurt contributor experience | H | L | Cargo feature gating; document build times | 5b |
| R12 | WebKitGTK canvas performance misses 16 ms | M | M | Canvas2D with LOD and culling, worker offload, benchmark early in Phase 3 on Linux; PixiJS fallback decision only with data | 3 |
| R13 | No Secret Service on headless Linux breaks credential storage | M | L | Memory-only prompt fallback, pgpass/env support, documented | 1 |
| R14 | Redaction misses sensitive data in logs or exports | M | H | Default "don't store messages", detectors + tests, `REDACTION_BEST_EFFORT` caveat, opt-in reveal only | 5a |
| R15 | Cross-platform claims made without native testing | M | M | Status reported per OS actually run; CI files marked not executed; you run native builds | all |
| R16 | Unbounded memory via an overlooked queue or map | M | H | Clippy `disallowed-methods` for unbounded channels, budget grants, flatness tests, soak tests | all |
| R17 | Scope creep: four evidence adapters + two UIs is large for one maintainer | H | M | Strict phase gates, CLI-first, adapters optional behind features | all |
| R18 | Weak-ID correlation creates misleading links (order 42 vs. user 42) | H | M | Weak-ID flagging, field-qualified matching, caveats | 5e |
| R19 | Confidence scores are read as probabilities | M | M | Bands first, "heuristic" label until calibrated, reliability tables | 2 |
| R20 | Hostile log input (zip bombs, giant lines) exhausts the machine | M | M | Hard caps (`performance.md` §4), fuzzing | 5a |
| R21 | Accidental push or publish, since the repo already has a GitHub `origin` remote | L | M | The agent never runs push or remote commands (brief §11); you push manually | all |
| R22 | PG version differences (catalog columns, functions such as `pg_current_xact_id` from PG 13) | M | M | Support matrix PG 14–18 tested in docker; version-gated queries | 1 |
| R23 | Logs Insights and Loki result caps truncate correlation searches | M | M | Recursive time-splitting, `TruncatedByLimit` reporting | 5b/5c |
