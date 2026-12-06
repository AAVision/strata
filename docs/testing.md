# Testing strategy

## Layers

| Layer | Tooling | Scope | Runs where |
|---|---|---|---|
| Unit | `cargo test` | Pure logic: shape classes, sketches, change-point math, fingerprinting, redaction, SQL guard | everywhere |
| Property | `proptest` | Parsers never panic; sketch merge is associative; guard accepts all builder output; checkpoint-resume yields an identical event set | everywhere |
| Contract | `evidence_sources::contract` | Every adapter vs. its mock/fixture (`evidence-sources.md` §3) | everywhere |
| Integration (Postgres) | docker compose fixture DB on PG 14–18 | Connector read-only layers, schema discovery, scans, Séance | where Docker exists; tests skip with an explicit "SKIPPED: no docker" line, never a silent pass |
| Ground-truth evaluation | `stratadb eval` | Precision/recall of era detection against `ground_truth.json` | local + CI definition |
| Golden | `insta` snapshots | JSON/HTML report structure, Biography JSON | everywhere |
| Mock services | `wiremock` (HTTP), the AWS SDK's custom endpoint and replay test utilities | CloudWatch (awsJson 1.1 protocol), Grafana, Loki: pagination, throttling (429 / `ThrottlingException`), late events, partial failures | everywhere, no live accounts |
| Fuzz | `cargo-fuzz` (needs nightly; run locally) | Every parser, the SQL guard, the OTLP decoder, the regex rule compiler | local / nightly CI definition |
| Miri | `cargo +nightly miri test` | Limited value: our crates forbid `unsafe`. Run on pure-logic crates (`core`, `eras`, `incidents`) to catch UB in dependencies along those paths | local |
| Supply chain | `cargo deny`, `cargo audit` | Licenses, advisories, bans | CI definition |
| Frontend | `vitest`, `eslint`, `tsc --noEmit`; Playwright on the web build; `tauri-driver` e2e (Linux and Windows only; it doesn't support macOS) | Components, canvas math, keyboard navigation | local / CI definition |
| Performance | see `performance.md` | | local; CI definitions for regression compare |

## Who runs what (decided 2026-12-06)

- **Claude, every phase:** `cargo fmt --check`, `cargo clippy -D warnings`, `cargo build --all-features`, plain `cargo test` (unit, property, golden, and mock-server tests bound to `127.0.0.1`), and frontend lint, type-check and build. Results are reported verbatim.
- **Claude never:** starts Docker containers, creates or generates databases (fixtures included), connects to any PostgreSQL, or calls CloudWatch, Grafana or Loki.
- **You (manual):** fixture generation, Postgres integration tests, DB-backed benchmarks and memory profiles, CloudWatch/Grafana/Loki checks, and the UI. Instructions are in [`../TESTING.md`](../TESTING.md), updated each phase.
- Tests that need a DB or an external service are `#[ignore]` and also require `STRATADB_TEST_PG_URL` (or the adapter's equivalent). A plain `cargo test` never touches them.
- The fixture generator refuses to write unless the host is `localhost`/`127.0.0.1` and the database name starts with `stratadb_fixture`.

## Rules

- Never report a test as passing unless it ran. Skips are printed and counted.
- No claim that an adapter works against a real service unless it was tested against that service. Mock-only status is written in each adapter's doc.
- Cross-platform status comes from native runs only. Until the workflows run on real macOS and Windows runners, the README says "tested on: <the OS actually used>".
- CI workflow files are written locally and headed with `# NOT YET EXECUTED ON A NATIVE RUNNER`.
- Fixtures are 100% synthetic. A test greps fixtures for patterns resembling real secrets (AWS keys, private keys) and fails if any are found.
