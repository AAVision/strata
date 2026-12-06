# StrataDB (working name)

A local-first, read-only desktop tool and CLI for investigating a messy PostgreSQL database and reconstructing how it got that way, using evidence from the database itself and optional log, trace and observability sources.

- **Dig Site:** detects *eras* (ranges where data conventions changed) per table, and *faults* across tables.
- **Séance:** an evidence-based biography of a single row.

Every output is labelled **OBSERVED** or **INFERRED**, with a confidence and its evidence. StrataDB never writes to your database and never sends data off your machine.

## Status

**Phase 0 (architecture and risk): documentation only. No working code yet.**

Not yet tested on any OS; nothing has been built or benchmarked.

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
