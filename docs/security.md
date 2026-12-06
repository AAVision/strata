# Security model

## 1. Assets and threats

| Asset | Threat | Primary control |
|---|---|---|
| Target database integrity | The tool writes, locks or degrades prod | Layered read-only enforcement (§2), load limits (§3) |
| Target database availability | Long queries, lock queues, vacuum horizon held back | Short transactions, timeouts, concurrency caps (§3) |
| Data confidentiality | Raw values persisted, exported, or sent off-machine | No raw values in the store (ADR-0004), redaction, no network egress except to configured sources |
| Credentials | Plaintext on disk or in git | OS keychain, fallbacks never write plaintext (§4) |
| Local machine | Hostile log input (zip bombs, giant lines, deep JSON) | Size limits, fuzzing (see `performance.md` §4) |
| External accounts (AWS, Grafana) | The tool mutates resources or runs up cost | Read-only API allow-list, cost preview (§5) |

## 2. Read-only enforcement for PostgreSQL (layered)

No single layer is trusted on its own.

**Layer 1: role (recommended, documented, not enforced by us).** The user should connect with a dedicated role:

```sql
-- Run by a DBA, not by StrataDB.
CREATE ROLE stratadb_ro LOGIN PASSWORD '…' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
GRANT CONNECT ON DATABASE app TO stratadb_ro;
GRANT pg_read_all_data TO stratadb_ro;          -- PG 14+; otherwise GRANT USAGE/SELECT per schema
ALTER ROLE stratadb_ro SET default_transaction_read_only = on;
ALTER ROLE stratadb_ro SET statement_timeout = '30s';
```

On connect, StrataDB checks `rolsuper`, `has_table_privilege(…, 'INSERT,UPDATE,DELETE,TRUNCATE')` on a sample of tables, and `pg_is_in_recovery()`. If the role can write, the UI shows a persistent warning. We don't refuse to connect, because many users only have one role.

**Layer 2: session startup parameters.** These are sent in the startup packet via `PgConnectOptions::options`:
`default_transaction_read_only=on`, `statement_timeout`, `lock_timeout`, `idle_in_transaction_session_timeout`, `application_name=stratadb`.
After connecting we run `SHOW transaction_read_only` and abort if it isn't `on`.

**Layer 3: explicit transactions.** Every unit of work runs inside `BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED READ ONLY`, followed by `SET LOCAL statement_timeout = …` and `SET LOCAL lock_timeout = …`. This layer survives poolers such as PgBouncer in transaction mode, which may drop startup parameters. The transaction always ends with `ROLLBACK`, never `COMMIT`: there is nothing to commit, and rollback is the safer default.

**Layer 4: SQL guard (unit-tested and fuzzed).** All SQL is produced by an internal typed builder. Before execution, each statement goes through `pg_connector::guard::check(&str)`, which:
- parses the statement with `sqlparser` (PostgreSQL dialect) and requires exactly one statement;
- accepts only `Query` (SELECT / WITH … SELECT / VALUES), or `EXPLAIN (FORMAT JSON) <Query>` without `ANALYZE`;
- rejects `SELECT … INTO`, locking clauses (`FOR UPDATE/SHARE/NO KEY UPDATE/KEY SHARE`), data-modifying CTEs (`WITH x AS (DELETE …)`), and anything that fails to parse;
- requires every function call to be on an **allow-list** of the functions our builder actually uses (`count`, `avg`, `length`, `translate`, `jsonb_object_keys`, `pg_xact_commit_timestamp`, `age`, …). An allow-list beats a deny-list here, because PostgreSQL has side-effecting functions that are legal in read-only transactions: `pg_terminate_backend`, `pg_cancel_backend`, `pg_advisory_lock`, `pg_sleep`, `set_config`, `pg_notify`, `dblink*`, `lo_*`, and `txid_current()` (which assigns an XID).

Session-setup statements (`SET LOCAL …`, `BEGIN … READ ONLY`, `ROLLBACK`) go through a separate code path that accepts only exact, parameter-validated templates.

Tests:
- A table-driven unit test with every disallowed form: DML, DDL, `COPY`, `CALL`, `DO`, `SET`, `RESET`, `LISTEN/NOTIFY`, `VACUUM`, `ANALYZE`, `LOCK`, `PREPARE/EXECUTE`, multi-statement strings, comment tricks (`SELECT 1; -- \n DELETE`), and dollar-quoted bodies.
- A property test: random builder output always passes the guard, and random mutations of it either pass or are rejected, never panic.
- A fuzz target on `guard::check`.
- An integration test against a dockerized Postgres proves layers 2 and 3 independently. With the guard disabled through a `#[cfg(test)]` hook, a write still fails with SQLSTATE `25006` (read_only_sql_transaction).

**Layer 5: no user-supplied SQL in v1.** Users pick tables and columns. They never type SQL against the target, so no "SQL console" will be built.

## 3. Not degrading production

Read-only is not the same as harmless. Mitigations for the known ways a SELECT can hurt:

| Risk | Mitigation |
|---|---|
| Our `AccessShareLock` blocks a migration's `AccessExclusiveLock`, and then every query queues behind the migration | Short statements (default `statement_timeout` 30 s, configurable), one short transaction per window, `lock_timeout` 2 s, never hold a transaction open across user think-time |
| A long snapshot holds back the xmin horizon and causes vacuum bloat on prod | READ COMMITTED with short transactions. No long REPEATABLE READ snapshots. `idle_in_transaction_session_timeout` 10 s |
| Seq scans on huge tables | `EXPLAIN (FORMAT JSON)` cost guard before every non-trivial query. Queries whose estimated rows or cost exceed thresholds are refused with an explanation, unless the user explicitly raises the limit for that table |
| Too many connections | Pool max defaults to 2 (configurable, hard cap 8). Bounded concurrency per scan |
| Running against a hot standby | Supported and recommended. Queries can be cancelled by replication conflicts (SQLSTATE `40001`), and we retry with backoff and report it |
| A FK lookup on an unindexed child column | Séance checks `pg_index` first. Without an index, the lookup is skipped and reported as "not checked: would require full scan" |

## 4. Credentials

- PostgreSQL passwords and Grafana tokens are stored with the `keyring` crate (macOS Keychain, Windows Credential Manager, Linux Secret Service). The store keeps only a keyring *reference* (`service=stratadb, account=<uuid>`).
- **Fallback when no Secret Service exists** (headless Linux, minimal WMs):
  1. Default: prompt for the secret at the start of each session and keep it in memory only, wrapped in `secrecy::SecretString`, zeroized on drop.
  2. Optional: read `PGPASSWORD` or a user-managed `~/.pgpass`/`PGPASSFILE`, the standard libpq mechanisms. StrataDB never writes these files. SQLx's pgpass support must be verified in Phase 1.
  3. Linux kernel keyutils is **not** used as a silent fallback, because it does not survive reboot and would surprise users.
- **AWS:** by default StrataDB stores no AWS secrets. It uses the SDK's default credential chain (env vars, `~/.aws/credentials` and config profiles, SSO, IMDS/ECS roles, `AssumeRole` through profiles). Config stores profile names, regions, role ARNs and the credential mode only.
- **Pasted AWS keys (opt-in, desktop only):** the pasted text is parsed in Rust (`source-cloudwatch/src/keys.rs`); secret and token are held as `SecretString` (redacted `Debug`) and only a masked preview (`AKIA…WXYZ`) crosses back to the UI. Storage is either process memory (default; gone on quit) or one OS keychain entry, service `stratadb`, account `aws:<source name>`, holding JSON `{id, secret, token}`. Never config files, the SQLite store, logs or error messages. Deleting a source or replacing its keys deletes the previous entry. Keys are used only to sign requests to the read-only API allow-list. Residual risks: the paste passes through the system clipboard and the WebView's memory, and a long-lived key with broad rights is dangerous anywhere; the UI recommends temporary keys or a read-only IAM user.
- Nothing secret goes into config files, the SQLite store, logs (`tracing` fields holding secrets are wrapped in types whose `Debug` prints `***`), crash output or exports.
- `.gitignore` will exclude local config and store paths. Fixtures contain only synthetic credentials for local docker containers, clearly marked.

## 5. External sources are read-only

Each adapter declares a static allow-list of the API operations it may call, and a unit test asserts that no other client method is referenced.

| Source | Allowed operations |
|---|---|
| CloudWatch Logs | `DescribeLogGroups`, `FilterLogEvents` (never with `unmask`), `StartQuery`, `GetQueryResults`, `StopQuery` (stops our own query only); `sts:GetCallerIdentity` for validation. Enforced by `source-cloudwatch/src/api.rs` tests. Follow mode polls instead of using `StartLiveTail` |
| Grafana | `GET /api/health`, `GET /api/datasources`, `GET /api/datasources/uid/:uid`, `POST /api/ds/query` (a read query despite being POST) |
| Loki | `GET /loki/api/v1/query_range`, `/labels`, `/label/:name/values`, `/series`, `/tail` (WebSocket) |
| OTLP receiver | Accepts data on `127.0.0.1`/`::1` only. Binding to any other address is a config validation error |

A minimal read-only IAM policy for CloudWatch will be documented in `docs/sources/cloudwatch.md` (Phase 5b).

## 6. Data handling

- **No raw row values in the store** (ADR-0004). It holds aggregates, sketches, keyed hashes, counts and row identifiers only.
- **Display masking:** column names matching sensitive patterns (`email`, `phone`, `ssn`, `password`, `token`, `secret`, `card`, `iban`, `address`, `dob`, `birth`, `ip`) are masked by default, and so are values matching detectors (email, Luhn-valid 13–19 digit numbers, JWTs, AWS access key IDs, long high-entropy tokens). The user can reveal values per field for the current session. The reveal is never persisted.
- **Redaction is best-effort.** Docs and the UI say so. It applies by default to UI display and every export.
- **No egress:** no telemetry, no update checks, no crash reporting, no LLM calls, no remote fonts or CDNs. The only outbound connections are to the target database and the evidence sources the user configured. A CI test in Phase 6 runs the CLI under a network namespace to check this on Linux.

## 7. Supply chain

`cargo deny` (licenses, banned crates, duplicate versions, advisory DB) and `cargo audit` run in CI definitions. Dependencies are added only with a one-line justification in the PR or phase report. Lockfiles are committed.
