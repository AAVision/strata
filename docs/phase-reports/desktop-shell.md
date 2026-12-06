# Desktop shell report (built ahead of Phase 2, at the maintainer's request)

Date: 2026-12-06.

## What was built

| Item | Where |
|---|---|
| URL parsing: `postgres://` / `postgresql://`, percent-decoding, IPv6, `sslmode`, `sslrootcert`; rejects `options=` and unknown parameters; password split into a `SecretString`; redacted preview | `crates/pg-connector/src/url.rs` |
| `stratadb conn add NAME --url …` (or `STRATADB_URL`) | `crates/cli` |
| Shared keychain module and shared default store path for CLI and desktop | `crates/store/src/secrets.rs`, `stratadb_store::default_path()` |
| Tauri 2 backend: 10 commands, typed `{kind, message}` errors, up to 4 open sessions, store calls off the async runtime | `apps/desktop/src-tauri` |
| React UI: connection form (URL or fields, live redacted preview, save + keychain), sidebar (sessions, saved connections, delete confirm, theme), Safety, Schema (virtualized list, `/` and ↑/↓), Dig Site empty state, offline SQL guard | `apps/desktop/src` |
| Security: capabilities `core:default` only, no shell/fs/http plugins, strict CSP, no remote fonts or scripts, no updater | `src-tauri/capabilities/default.json`, `tauri.conf.json` |
| Icon: original "core sample" mark generated from `apps/desktop/assets/icon-source.png` | `src-tauri/icons` |

## Verification I ran (Linux x86_64 container, Rust 1.97.0, Node 22)

| Check | Result |
|---|---|
| Engine: `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -D warnings` | clean |
| Engine: `cargo test --workspace` | **64 passed, 0 failed, 5 ignored** (ignored = need PostgreSQL). +6 URL-parsing tests |
| Engine: `cargo deny check` | advisories, bans, licenses, sources ok |
| Desktop backend (`apps/desktop/src-tauri`): `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo test` | clean; **5 passed** |
| Frontend: `npm run typecheck`, `npm run lint`, `npm test`, `npm run build` | clean; **8 passed**; bundle 353 kB JS (110 kB gzip), 27 kB CSS |
| `tauri build --debug --no-bundle` (frontend embedded, strict CSP active) | builds and starts under Xvfb + WebKitGTK |
| UI driven with xdotool, no database involved | URL preview shows host/db/user/sslmode with the password hidden; an `options=` URL is rejected with an explanation; dark theme and Fields tab render correctly. Screenshots in `docs/screenshots/` |
| `stratadb conn add NAME --url …` | saves host/port/db/user/sslmode; `options=` rejected |

Bug found and fixed during this work: saving a connection *without* "remember password" while the password was inside the URL would have connected with no password. The backend now takes the password from that URL for the session only.

Visual bug fixed: WebKitGTK drew the native `<select>` white in dark mode; it is now custom-styled.

## Not verified

- Nothing was run against PostgreSQL (your instruction). Connecting, Safety and Schema in the UI are untested against a live server.
- The app was built on Linux only. macOS (WKWebView, Keychain prompts) and Windows (WebView2) are untested.
- The Safety, Schema and SQL guard tabs only appear inside a session, so they could not be exercised without a database. They are type-checked and linted, not seen running.
- No UI frame-time measurements yet. The schema list is virtualized; the Dig Site canvas, the main performance target, doesn't exist yet.
