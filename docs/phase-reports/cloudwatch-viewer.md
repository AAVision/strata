# CloudWatch viewer report (built ahead of Phase 2, at the maintainer's request)

Date: 2026-12-06.

## What was built

| Item | Where |
|---|---|
| Normalized `EvidenceEvent`, object-safe `EvidenceSource` trait, capability flags, common filter (pre-join and post-join halves) | `crates/evidence-sources` |
| Log parsing: JSON (level/message/timestamp keys, nested `log.level`, `exc_info` tracebacks), AWS Lambda runtime and platform lines, plain text; JSON depth/width bounds; 256 KB message cap | `evidence-sources/src/parse.rs` |
| ID extraction: request/trace/span/task ids from fields, `*_id` entity fields, X-Ray, W3C `traceparent`, `request_id=` text, Celery task ids; max 16 per event | `evidence-sources/src/ids.rs` |
| Redaction (display/export): emails, AWS keys, JWTs, bearer tokens, `password=`/`token=` values, URL passwords, Luhn-valid card numbers, sensitive JSON keys | `evidence-sources/src/redact.rs` |
| Multi-line joining per stream (split Python tracebacks, a traceback following its ERROR line), bounded | `evidence-sources/src/multiline.rs` |
| Fingerprinting: Python exceptions (type + in-app frames), DB errors, Celery failures and time limits, timeouts, generic error lines; templates; bounded incident (10k) and pattern (5k) tables; histogram and sparklines | `crates/incidents` |
| Result sets: sort, dedup by event id, join, post-join filter, analyze, newest-first paging, filters by incident / pattern / id / stream / level / text, redacted views, explicit single-event reveal | `incidents/src/view.rs` |
| CloudWatch adapter: profiles (headers only), SSO / env / assumed role, validate, log groups, FilterLogEvents (3 groups concurrently, newest time slices first, limits, cancel, backpressure), Logs Insights (start/poll/stop, actual cost), rough cost estimate, follow mode (overlap + dedup + gap warnings), error mapping with actionable messages | `crates/source-cloudwatch` |
| Read-only allow-list test for AWS operations | `source-cloudwatch/src/api.rs` |
| Desktop Logs mode: sources, group picker, query bar, histogram (click to zoom), Incidents / Events / Patterns / Logs Insights tabs, detail drawer, id pivots, follow, progress events, cancel | `apps/desktop/src/features/logs`, `src-tauri/src/logs.rs` |
| CLI: `stratadb cw profiles / validate / groups / query / insights` (Insights needs `--yes`) | `crates/cli/src/cw.rs` |
| Fake CloudWatch endpoint with deterministic synthetic logs (history + live), simplified filter patterns, Insights | `fixtures/cw-mock` |
| Paste access keys (follow-up request): parser for `export`/`set`/`$Env:`/`setx`/credentials-file lines, chains and lost line breaks; validation (AKIA/ASIA id, secret shape, ASIA needs a token); masked preview; memory-only or OS keychain (`aws:<source>`); Update keys; delete removes the keychain item | `source-cloudwatch/src/keys.rs`, `config.rs` (`CredentialMode`, `connect_with_keys`), `store/src/secrets.rs`, `src-tauri/src/logs.rs`, `features/logs/KeysInput.tsx`, `UpdateKeysDialog.tsx` |
| Store migration 2: `evidence_sources` (no secrets) | `crates/store/migrations/0002_evidence_sources.sql` |

## Verification I ran (Linux x86_64, Rust 1.97.0)

| Check | Result |
|---|---|
| Engine `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -D warnings` | clean |
| Engine `cargo test --workspace` | **119 passed, 0 failed, 5 ignored** (ignored = need PostgreSQL) |
| …of which against a local mock CloudWatch (wiremock, awsJson 1.1 + STS) | 9 tests: pagination, throttling retried, persistent throttling reported, max-events truncation, source-side level filter, validate + paginated log groups, access denied, Insights polling + actual cost, follow dedup with a late event |
| `cargo deny check` | ok, after updating `time` 0.3.45 → 0.3.47 for RUSTSEC-2026-0009 (raises the dependency floor to Rust 1.88) |
| Desktop backend clippy + tests | clean, 5 passed |
| Frontend typecheck, lint, tests, build | clean, 11 passed |
| Desktop app driven with xdotool against `stratadb-cw-mock` (no AWS) | add source → list groups → 6 h query (≈9.9k events → 7 incidents, outage visible) → incident expand with request ids → events + detail drawer → patterns → Insights estimate → follow mode. Screenshots in `docs/screenshots/cloudwatch-*.png` |
| CLI against the mock | `cw validate`, `cw groups`, `cw query --level error` |

## Paste-keys verification (added later the same day)

| Check | Result |
|---|---|
| Engine tests | **125 passed, 0 failed, 5 ignored**; clippy clean (collapsible-if fixes for the 1.88 floor, which allows let-chains) |
| Parser unit tests | quotes, other shells, credentials-file lines, `;`/`&&` chains, lost line breaks, `setx`, commented-out lines, prefix-named variables rejected, ASIA without token rejected, `Debug` never prints secrets |
| Signing test (wiremock) | requests carry `Credential=AKIAIOSFODNN7EXAMPLE/…` when pasted keys are given; pasted-keys mode without keys errors |
| Desktop app against the mock | paste (masked, preview, region hint) → save with remember off → groups listed; Update keys with an ASIA key and no token → error shown; with token → saved, Check access ok; restart → "no access keys … Update keys". The stored config row contains `"credentials":"pasted_keys"` and no key material; a grep of the app's data folder for the secret finds nothing. Screenshot `docs/screenshots/cw-paste-keys.png` |
| **Not verified** | "Remember in OS keychain" on macOS Keychain (this Linux box has no keychain service; the code path is the same `keyring` crate used for database passwords) and real AWS signing with pasted keys. Both are in TESTING.md §5.2 |

## Bugs found and fixed by running it

- A query capped at "max events" kept the oldest events (CloudWatch returns ascending). Queries now walk time slices newest-first, so the newest events are kept, and the badge says older ones were not fetched.
- The level filter ran before multi-line joining and dropped stack-trace frames ("UnknownException in ?"). It is now split: a lenient source-side filter, then the strict filter after joining.
- A Celery error line and the traceback that followed it in separate events became two incidents. A traceback now joins the ERROR line that introduced it.
- Follow mode's first poll reached 5 minutes before the follow start (the overlap). Reads are now clamped.
- Pasted keys whose line breaks were lost (seen when typing the paste in) were not recognised. The parser now finds `AWS_…=` pairs anywhere in the text.
- Layout: full-width selects (class merging), a mock badge overlapping buttons, a squeezed message column when the drawer is open.

## Not verified / limits

- **Never run against real AWS** (your instruction). Real-account behaviour (SSO refresh, cross-account roles, throttling quotas, Insights statistics) is mock-only (`MOCK_ONLY`) until you run TESTING.md §5.
- Not built on macOS or Windows.
- Results are in memory only. Persistent ingestion with checkpoints across restarts, user-defined field mappings and ID rules are not built yet.
- The Insights cost estimate is rough by nature (storedBytes is compressed). The actual cost is shown after a run.
- The mock's filter-pattern support is simplified (terms, `?` alternatives, quoted phrases; JSON patterns are not evaluated).
