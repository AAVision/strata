# Roadmap and phase exit criteria

Each phase ends with a report: what was built, tests run with real output, benchmarks and memory profiles on stated hardware, limitations, and exact verification commands. The next phase starts only after your approval.

| Phase | Deliverable | Exit criteria |
|---|---|---|
| 0 | These docs | Your approval of the decisions in `phase-0-review.md` |
| 1 Foundation | Workspace (`core`, `pg-connector`, `store`, `profiler` schema discovery, `cli`), fixture DB generator (XS, S) with `ground_truth.json`, docker compose (PG 14–18), benchmark harness, CI workflow files (unexecuted) | Guard tests and fuzz target exist and pass locally; read-only layers proven by integration tests; `stratadb schema --json` works against the fixture; harness reports RSS and timings; fmt/clippy clean |
| 2 Era engine | Signatures, detectors, refinement, faults, JSON/HTML report, `stratadb eval` | P1 exit criteria; published precision/recall per defect kind; throughput and flatness numbers (S vs. M) |
| 3 Dig Site UI | Tauri shell, canvas strata, boundaries (solid/dashed), fossils, faults, evidence panel, dig line | Frame-time numbers on macOS (your machine) and on Linux WebKitGTK *if* run there; cold-start number |
| 4 Séance (DB only) | Biography engine, timeline, XYFlow satellites, xmin reliability report | P2 exit; latency p95 ≤ 2 s on S, or a documented bottleneck |
| 5a Evidence core | Trait, contract suite, file adapter, mapping/ID UI, log generator, incidents | Contract suite passes; parse MB/s reported; fuzzed parsers |
| 5b CloudWatch | Adapter vs. mocks | P3 exit; `MOCK_ONLY` unless you run a live check |
| 5c Grafana/Loki | Adapter vs. mocks | Contract suite; `MOCK_ONLY` unless you run a live check |
| 5d OpenTelemetry | OTLP import, localhost receiver (off by default) | Contract suite; receiver refuses non-loopback binds |
| 5e Correlation | Links, Séance/Dig Site evidence integration | Link precision on fixtures where log IDs match DB rows |
| 6 Hardening | L-scale, 100 M events, fuzz campaigns, soak, security review | Flat memory at L; no leak slope over 24 h; review findings closed or documented |
| 7 Local packaging | Unsigned dmg/NSIS/deb/rpm/AppImage + SHA-256 | Built natively on each OS you provide; marked UNSIGNED; nothing uploaded |
