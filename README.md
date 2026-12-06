# StrataDB

A local-first, read-only desktop tool and CLI for investigating a messy PostgreSQL database and reconstructing how it got that way, using evidence from the database itself and optional log, trace and observability sources.

- **Dig Site:** detects *eras* (ranges where data conventions changed) per table, and *faults* across tables.
- **Séance:** an evidence-based biography of a single row.

Every output is labelled **OBSERVED** or **INFERRED**, with a confidence and its evidence. StrataDB never writes to your database and never sends data off your machine.

## Status

**Phase 1 (foundation) + desktop shell + CloudWatch viewer.** The CLI and the desktop app can connect to any PostgreSQL by URL or by fields, report which read-only safety layers are active, and explore the schema. They can also investigate AWS CloudWatch Logs: errors are fingerprinted into incidents, messages into patterns, request and trace ids become pivots, and Logs Insights runs only after a cost estimate. Era detection (the Dig Site's data) is Phase 2.

Built and unit-tested on Linux x86_64 only (the desktop app was launched there under WebKitGTK). Not yet built on macOS or Windows, and not yet run against a real PostgreSQL by the developer; see [TESTING.md](TESTING.md) for the manual checks. Details: [Phase 1 report](docs/phase-reports/phase-1.md), [desktop shell report](docs/phase-reports/desktop-shell.md), [CloudWatch viewer report](docs/phase-reports/cloudwatch-viewer.md).

```bash
cargo build --release -p stratadb-cli && ./target/release/stratadb --help    # CLI
cd apps/desktop && npm ci && npm run tauri dev                               # desktop app
```

![CloudWatch incidents](docs/screenshots/cloudwatch-incidents.png)

Try the log viewer without AWS: `cargo run -p stratadb-cw-mock --release`, then `STRATADB_CW_ENDPOINT=http://127.0.0.1:4599` (see TESTING.md §5.0).

## Testing

See [TESTING.md](TESTING.md) for how to build, run the tests, and test manually against PostgreSQL and CloudWatch.

## Docs

- [Architecture](docs/architecture.md)
- [Evidence and confidence model](docs/evidence-model.md)
- [Security model](docs/security.md)
- [Sampling and column signatures](docs/sampling-and-signatures.md)
- [Era detection design](docs/eras-design.md)
- [Séance design](docs/seance-design.md)
- [Evidence sources, ingestion, checkpoints](docs/evidence-sources.md)
- [Local store schema](docs/local-store.md)
- [Performance budgets and benchmark plan](docs/performance.md)
- [Testing strategy](docs/testing.md)
- [Prototype plan](docs/prototypes.md)
- [Honest limits](docs/limits.md)
- [Risk register](docs/risk-register.md)
- [Roadmap](docs/roadmap.md)
- [Decision records](docs/decisions/README.md)
- [Phase 0 review: open decisions](docs/phase-0-review.md)

## License

Apache-2.0. See [LICENSE](LICENSE).
