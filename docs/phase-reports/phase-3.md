# Phase 3 report: Dig Site UI

Date: 2026-12-06.

## What was built

| Item | Where |
|---|---|
| Backend commands: `era_scan` (open session; progress events `era-progress`; cancel between windows; report + claims saved for saved connections), `era_cancel`, `era_reports`, `era_report`, `era_demo` (synthetic fixture in memory, never saved), `era_report_html` | `apps/desktop/src-tauri/src/digsite.rs` |
| Pure layout and hit-testing: shared time scale across time-axis tables (so faults line up), own position scale for serial axes, era segments, gradual transition ranges, fault bands, dig-line era lookup, ticks | `src/lib/strata.ts` (+ tests) |
| Canvas 2D renderer (ADR-0009): earthy alternating strata, solid abrupt / dashed gradual boundaries with hatched transitions, fossils, fault bands and tabs, dig line with per-table era readout, hover and selection, device-pixel-ratio aware, redraws on theme change, self-measured draw time | `src/features/digsite/StrataCanvas.tsx` |
| Evidence panel: boundary (claim statement, interval, shape, confidence band with "heuristic" label, refinement result, per-feature cards with before/after share bars, PSI/q/persistence, caveat codes), fossil, fault (members, chance), table (axis claim, column classes, notes) | `EvidencePanel.tsx` |
| Dig Site panel: sensitivity toggle, scan/cancel, progress, saved-report history, HTML export, legend, caveats | `DigSitePanel.tsx` |
| Start-screen entry "Try the Dig Site on synthetic data" | `App.tsx` |

## Verification I ran (Linux x86_64)

| Check | Result |
|---|---|
| Desktop backend `cargo clippy --all-targets -D warnings` | clean |
| Frontend typecheck, lint, build | clean |
| Frontend tests | 14 passed (3 new: layout shares one time scale and splits eras; hit-testing of boundaries, faults and rows; dig-line eras incl. gradual transitions; month ticks) |
| App driven with xdotool under Xvfb, synthetic demo | start screen → demo → scan (9 boundaries, F1) → payments B1 evidence (÷100 magnitude bars, 4 probes) → orders B1 (status labels, demo only) → F1 panel → dig line. Screenshots: `docs/screenshots/digsite-*.png` |
| Draw time (WebKitGTK, software rendering, Xvfb, debug build) | `draw 1.0 ms (max 4.0 ms over 11 frames, 7 rows, 662×480 css px @1x)` |

## Not verified / limits

- **macOS frame time and cold start**: not measured (no Mac here). The canvas prints its own draw time so you can read it off (TESTING.md §6.3a).
- **Scan against a database from the UI**: not run (your instruction); the command shares the engine path verified offline.
- Large schemas: rows are drawn for every scanned table with no virtualization; above ~200 tables the canvas grows tall. Fine for the fixture; a table filter is the next step.
- Live value labels for database scans (ADR-0004 re-fetch, masked) are not implemented; database reports show keyed hashes.
- No per-table axis override or table subset in the UI yet (the CLI has `--table` and `--axis`).
