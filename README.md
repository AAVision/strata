# StrataDB (working name)

A local-first, read-only desktop tool and CLI for investigating a messy PostgreSQL database and reconstructing how it got that way, using evidence from the database itself and optional log, trace and observability sources.

- **Dig Site:** detects *eras* (ranges where data conventions changed) per table, and *faults* across tables.
- **Séance:** an evidence-based biography of a single row.

Every output is labelled **OBSERVED** or **INFERRED**, with a confidence and its evidence. StrataDB never writes to your database and never sends data off your machine.

## Status

**Phase 1 (foundation).** The CLI can save connections, report which read-only safety layers are active (`stratadb doctor`), and discover a database's schema (`stratadb schema`). Era detection and the desktop app come in later phases.

Built and unit-tested on Linux x86_64 only. Not yet built on macOS or Windows, and not yet run against a real PostgreSQL by the developer; see [TESTING.md](TESTING.md) for the manual checks. Details: [Phase 1 report](docs/phase-reports/phase-1.md).

```bash
cargo build --release -p stratadb-cli
./target/release/stratadb --help
```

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
