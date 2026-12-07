# Strata

A local-first, read-only desktop tool and CLI for investigating a messy PostgreSQL database and reconstructing how it got that way, using evidence from the database itself and optional log, trace and observability sources.

- **Dig Site:** detects *eras* (ranges where data conventions changed) per table, and *faults* across tables.
- **Séance:** an evidence-based biography of a single row.

Every output is labelled **OBSERVED** or **INFERRED**, with a confidence and its evidence. Strata never writes to your database and never sends data off your machine.

## Status

**Phases 1–4 plus evidence sources, with a redesigned desktop UI.** What works today:

- **Databases:** connect to any PostgreSQL by URL or fields (read-only sessions; passwords only in the OS keychain), a safety report, and the schema as a searchable list or an interactive relationship map.
- **Dig Site:** era and fault detection per table, drawn as strata you can zoom and brush in time; exportable as a self-contained HTML report.
- **Séance:** the biography of one row: parents and children as a graph, the writing transaction, its era, and log lines that mention it.
- **Logs & evidence:** CloudWatch Logs, log files (text, JSON lines, .gz), Grafana Loki (read-only LogQL) and OTLP/JSON files. Errors are grouped into incidents, messages into patterns, and ids such as `order_id` can be checked against the database (“Database links”).
- **Demo workspace:** every view on synthetic data generated in memory, no database needed.
- Navigation: an icon rail, a resizable context sidebar (⌘B), ⌘K command palette, ⌘1–5 for session tabs, light and dark themes.

Built and tested on Linux x86_64 only (the desktop app was driven there under WebKitGTK). Not yet built on macOS or Windows, and not yet run by the developer against a real PostgreSQL, CloudWatch or Loki; see [TESTING.md](TESTING.md) for the manual checks. Phase reports: [1](docs/phase-reports/phase-1.md), [2](docs/phase-reports/phase-2.md), [3](docs/phase-reports/phase-3.md), [4](docs/phase-reports/phase-4.md), [desktop shell](docs/phase-reports/desktop-shell.md), [CloudWatch viewer](docs/phase-reports/cloudwatch-viewer.md).

```bash
cargo build --release -p strata-cli && ./target/release/strata --help    # CLI
cd apps/desktop && npm ci && npm run tauri dev                               # desktop app
```

Installers (`.dmg`, `.deb`/`.rpm`/`.AppImage`, Windows `.exe`): `scripts/package.sh` (see [docs/packaging.md](docs/packaging.md)).

![Home](docs/screenshots/ui-home.png)

| Schema map | Dig Site (zoomed) |
| --- | --- |
| ![Schema map](docs/screenshots/ui-schema-map.png) | ![Dig Site](docs/screenshots/ui-digsite-zoom.png) |
| **Logs → rows** | **Dark theme** |
| ![Logs linked to rows](docs/screenshots/ui-logs-to-rows.png) | ![Schema map, dark](docs/screenshots/ui-schema-map-dark.png) |

Try the log viewer without AWS: `cargo run -p strata-cw-mock --release`, then `STRATA_CW_ENDPOINT=http://127.0.0.1:4599` (see TESTING.md §5.0).

**Renamed from StrataDB.** Saved connections, keychain passwords and the local store from StrataDB builds are picked up automatically, and `STRATADB_*` environment variables still work. The app's window settings (theme, panel widths) start fresh once.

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
