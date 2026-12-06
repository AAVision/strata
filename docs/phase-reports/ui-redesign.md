# Rename to Strata and UI redesign

Date: 2026-12-06.

## What changed

**Rename.** StrataDB → Strata across code, docs, binaries (`strata`), roles and the fixture database. Compatibility kept: the keychain service falls back to the old `stratadb` entries (and copies them to `strata`), the local store is copied from the old location if the new one is missing, the fixture guard accepts both database-name prefixes, and `STRATADB_*` environment variables are read when no `STRATA_*` one is set. The Tauri identifier changed, so webview settings (theme, panel widths) start fresh once.

**Navigation.**
- An icon rail: Home, Databases (with an open-session badge), Logs & evidence, and Demo.
- A context sidebar for the chosen area: resizable, remembered, and toggled with ⌘B.
- Breadcrumb session headers, with session tabs on ⌘1–5.
- A ⌘K command palette for screens, sessions, saved connections, sources and theme.
- A Home screen with three ways in: a database, logs, or the demo.
- Open sessions and log views stay mounted while hidden, so scans, row biographies and log results survive switching areas.

**Analysis views (xyflow + d3).**
- **Schema map:** an xyflow relationship map laid out with dagre.
  - One card per table, with rows, columns, PK, time axis and FK issues.
  - Edges run child → parent: dashed for NOT VALID, red where no index supports the FK.
  - Neighbour focus, a resizable detail drawer, a minimap, and "only linked tables".
  - At most 250 tables are drawn; FK-connected tables come first.
- **Dig Site:** d3-zoom on the time axis (wheel/pinch to zoom, drag to pan, double-click to reset), plus d3 time ticks.
  - Drawing is clipped to the plot area, so gutter labels stay readable.
  - A d3-brush overview strip shows every boundary and the visible range, and stays in sync with the canvas.
- **Séance:** an xyflow row graph (parents → row → children, capped per table) replaces the hand-placed SVG. Adds a "Mentioned in logs" section.
- **Logs:** a d3 volume chart with brush-to-zoom and a hover readout.
  - A new result view for log files, Loki and OTLP/JSON files.
  - A **Database links** tab draws an xyflow flow: source → id kind → table, with existing and absent counts.
- **Demo workspace:** the schema map, Dig Site and "logs → rows" on in-memory fixture data, backed by new `demo_schema`, `demo_logs` and `demo_correlate` commands.

**Backend fix found while testing.** For open-ended ranges (files "all", demo), every event used to fall into one histogram bucket. Fixed in `strata-incidents`: the histogram follows the data's extent when the request starts at the epoch or is over 1,000× wider than the data. Bounded ranges (CloudWatch presets) are unchanged. A unit test was added.

**Bundle.** xyflow and dagre load lazily on first use. The main chunk is 575 kB minified (178 kB gzip); the graph chunk is 238 kB. Vite's size warning is gone.

## Verified here (Linux x86_64, WebKitGTK under Xvfb, debug build)

- Rust workspace: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`: 169 passed, 6 ignored.
- Desktop backend: clippy clean, 5 tests.
- Frontend: typecheck, lint, Vitest (18 tests, including the new command-palette matching tests), production build.
- Driven by hand in the app, with screenshots in `docs/screenshots/ui-*.png`:
  - Home.
  - Demo schema list → map → neighbour focus and drawer.
  - Demo Dig Site scan → wheel zoom → overview brush → reset.
  - ⌘K → "loki" → Enter.
  - Loki form.
  - Demo logs → Database links (30,142 links, 552 absent).
  - Log-file query on the synthetic `app.log`, leaving and returning to Logs (the result kept).
  - Dark theme on the map.

## Not verified

- macOS (WebKit on macOS, trackpad pinch-zoom, the ⌘ glyphs), Windows.
- A real PostgreSQL session in the new shell: the Schema map, the Séance graph and "Mentioned in logs" against the fixture DB, and Database links via `ev_correlate`.
- Grafana Loki and OTLP files against real services. TESTING.md §5.7 has the steps.
- Large schemas in the map (hundreds of tables): only the 7-table fixture was drawn.
