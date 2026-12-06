# How to test StrataDB

This guide is for **you, the maintainer**. It covers the manual tests against a real PostgreSQL database and real AWS CloudWatch. It is updated at the end of every phase. A section marked *(planned)* describes commands that don't exist yet. Their exact names may change, and the phase report will say so.

**Current status: Phase 1 + desktop shell + CloudWatch viewer.** Sections 3, 4.1–4.3, 5 and 6 work now. Sections marked *(planned)* do not exist yet.

---

## 1. Who tests what

| Check | Who runs it | Needs |
|---|---|---|
| `cargo fmt --check`, `cargo clippy`, `cargo build` (all features) | Claude (each phase) and you | Rust toolchain |
| Unit and property tests (`cargo test`): pure logic, SQL guard, parsers, sketches, mock-server tests on `127.0.0.1` | Claude (each phase) and you | Rust toolchain |
| Frontend lint, type-check and production build | Claude (Phase 3+) and you | Node LTS |
| Creating or generating any database (fixtures included) | **You only** | Docker |
| Integration tests against PostgreSQL | **You only** | Docker or your own DB |
| Anything against CloudWatch, Grafana or Loki | **You only** | Your accounts |
| Benchmarks that touch a database, and memory profiles of scans | **You only** | Docker or DB |
| Running the desktop app and judging the UI | **You only** | Your Mac |

Claude never starts containers, never creates databases, and never connects to your DB or AWS. Tests that need these are marked `#[ignore]` and only run when you pass `--ignored` and set the environment variables below. A plain `cargo test` never touches a database or the network.

---

## 2. One-time setup (macOS)

```bash
# Rust (stable) and components
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup component add rustfmt clippy

# Node LTS (for the desktop app, Phase 3+)
brew install node

# Optional tools used in later phases
cargo install cargo-deny cargo-audit          # supply-chain checks
brew install awscli                           # CloudWatch testing (Phase 5b)
```

Docker is already installed.

---

## 3. Build and self-contained checks (any phase)

From the repo root:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo build --workspace --all-features
cargo test  --workspace --all-features        # no DB, no network
```

Expected: all four succeed. `cargo test` prints a summary with N passed and M ignored. The ignored tests are the DB/AWS ones, which you run in §4–§6.

---

## 4. PostgreSQL testing

### 4.1 Synthetic fixture database (recommended first)

```bash
# Start a throwaway PostgreSQL 16 on 127.0.0.1:54329 (data in a docker volume)
docker compose -f fixtures/docker-compose.yml up -d

# Load the XS dataset (~240k rows, 7 tables in schema "shop", 11 injected defects).
# The generator refuses to run unless the host is local AND the database name starts with "stratadb_fixture".
cargo run -p stratadb-fixtures --release -- \
  --url postgres://stratadb_gen:stratadb_gen@localhost:54329/stratadb_fixture \
  --size xs --seed 42
```

Expected: one line per table with its row count, then `ground truth: fixtures/out/ground_truth.json (11 defects, 238269 rows total)`. Seed 42 always gives the same data.

You can preview the ground truth without touching any database:
```bash
cargo run -p stratadb-fixtures --release -- --dry-run --ground-truth /tmp/gt.json
```

Sizes: `xs` (~240k rows) and `s` (~10M rows, a few GB). **Don't** use `m` unless you decide to.

Optional: all supported versions at once (ports 54314, 54315, 54317, 54318 for PG 14, 15, 17, 18):
```bash
docker compose -f fixtures/docker-compose.yml --profile all up -d
```

To remove everything:
```bash
docker compose -f fixtures/docker-compose.yml --profile all down -v
```

### 4.2 Integration tests against the fixture

```bash
export STRATADB_TEST_PG_URL=postgres://stratadb_ro:stratadb_ro@localhost:54329/stratadb_fixture
cargo test --workspace -- --ignored
```

Expected: `5 passed` across `stratadb-pg-connector` (4) and `stratadb-profiler` (1). They prove:
- `session_is_read_only_with_timeouts`: every transaction is READ ONLY, with statement_timeout 30s, lock_timeout 2s and application_name `stratadb`;
- `server_rejects_writes_even_without_the_guard`: `CREATE TABLE`, `CREATE TEMP TABLE` and `CREATE SEQUENCE` fail with SQLSTATE `25006` even when the SQL guard is bypassed;
- `cannot_switch_transaction_to_read_write`: a running transaction can't be switched to read-write;
- `statement_timeout_is_enforced`: a 2 s `pg_sleep` is cancelled by a 200 ms timeout;
- `discovers_fixture_schema`: all `shop` tables are found, and the `order_items → orders` FK is reported as NOT VALID.

If any fail, send me the full output.

### 4.3 Manual checks with the CLI

```bash
cargo build --release -p stratadb-cli
alias stratadb=./target/release/stratadb

# Save a connection from a URL (a password in the URL goes to the Keychain; the URL is not stored):
#   STRATADB_URL='postgres://stratadb_ro:stratadb_ro@localhost:54329/stratadb_fixture?sslmode=disable' stratadb conn add fixture
# Or with fields. You'll be asked for the password (type: stratadb_ro);
# it goes to the macOS Keychain, never to a file. macOS may ask you to allow access.
stratadb conn add fixture --host localhost --port 54329 --db stratadb_fixture --user stratadb_ro --sslmode disable
stratadb conn list

# Safety report
stratadb doctor fixture
stratadb doctor fixture --json

# Schema discovery (saved to the local store unless --no-save)
stratadb schema fixture
stratadb schema fixture --json > /tmp/schema.json

# The SQL guard, offline (nothing is sent anywhere)
stratadb guard "SELECT count(*) FROM shop.orders"
stratadb guard "SELECT 1; DROP TABLE shop.orders"
stratadb guard "SELECT pg_terminate_backend(1)"

# Where the local store lives
stratadb store-path
```

What to expect:
- `doctor`: five layers, all `[ON  ]`, and exit code 0 (`echo $?`). There will be one warning, "Connected to a primary…", because the fixture is not a replica. Any `[WARN]` line gives exit code 3.
- `schema`: 7 tables under `shop.`. `shop.order_items` shows `1` in the "fk no index" column, which is deliberate.
- `guard`: the first statement prints `ACCEPTED` (exit 0); the other two print `REJECTED` with a reason (exit 2).

Try `stratadb doctor` with the owner account too, to see the warnings fire:
```bash
stratadb conn add fixture-owner --host localhost --port 54329 --db stratadb_fixture --user stratadb_gen --sslmode disable
stratadb doctor fixture-owner      # expect [WARN] on "1 role privileges" and exit code 3
```
Even as the owner, every StrataDB session is still read-only (layers 2–4).

### 4.3a Memory and speed of the local store (no database needed)

```bash
/usr/bin/time -l cargo run -q -p stratadb-bench --release -- store-insert --rows 200000
/usr/bin/time -l cargo run -q -p stratadb-bench --release -- store-insert --rows 2000000
```
Compare "maximum resident set size" between the two runs; it should stay roughly flat. Paste both outputs to me.

### 4.4 Era detection (Phase 2)

First, without any database (this is what I ran; it should match `docs/performance/eras-eval-2026-12-06.md`):

```bash
cargo run -p stratadb-cli --release -- eval --offline --seed 1 --seed 7 --seed 42 --seed 1234 --seed 99999 \
  --markdown /tmp/eval.md --html /tmp/eras-offline.html
open /tmp/eras-offline.html
```

Then against the fixture database you loaded in §4.1 (assumes a saved connection named `fixture` for the `stratadb_ro` role, §4.2):

```bash
# Same scoring, but every sample now comes from PostgreSQL through the read-only session
cargo run -p stratadb-cli --release -- eval --conn fixture --truth fixtures/out/ground_truth.json \
  --markdown /tmp/eval-db.md --html /tmp/eras-db.html

# Plain era scan of one table, then all tables
cargo run -p stratadb-cli --release -- eras fixture --table shop.orders
cargo run -p stratadb-cli --release -- eras fixture --html /tmp/eras.html --json /tmp/eras.json
```

What to expect: 9 era-detectable defects (D1–D9; D10 partial writes and D11 orphans are relationship checks, reported as out of scope), boundaries in customers, orders, payments, events and sessions, none in audit_log (the control table), and one cross-table fault on 2022-07-01 (orders + payments). The DB run differs from the offline run in one way you may notice: windows come from `pg_stats` histograms (the report says so), so boundaries can land in slightly different windows.

Please send me: both markdown files, and the stderr timing lines.

### 4.4a Séance (Phase 4): the biography of one row

Run a Dig Site scan first (§4.4) so Séance can place the row in its eras, then:

```bash
# An order: customer parent, payment child (indexed), order_items NOT checked (no index on order_items.order_id)
cargo run -p stratadb-cli --release -- seance fixture shop.orders 123
# An order inside the partial-write window (2023-10-01..15): pick one from ground_truth.json → D10 affected_order_ids
cargo run -p stratadb-cli --release -- seance fixture shop.orders <id from D10>
# A session after the device change (UUIDv7 key)
cargo run -p stratadb-cli --release -- seance fixture shop.sessions <an id from: SELECT id FROM shop.sessions ORDER BY id DESC LIMIT 1>
cargo run -p stratadb-cli --release -- seance fixture shop.orders 123 --json > bio.json
```

What to expect:
- Fields are masked where the column name is sensitive (`email`, `phone`); other values pass through the best-effort redactor.
- `xmin … class BULK_LOADED`: the fixture is loaded with COPY, so neighbours share one xmin. That is the correct verdict, and it **suppresses transaction-mate claims**. Commit timestamps say "track_commit_timestamp is off" unless you enabled it.
- `Not checked: child shop.order_items … no index starts with (order_id)`. Séance never scans an unindexed relationship. So the D10 partial write is *not* flagged here; the report says why.
- `sibling check shop.payments`: about 95% of peers have a payment, so the Wilson lower bound stays under 0.95 and no claim is made.
- `era B1 after: follows after` for a row after a detected boundary.
- In the desktop app: **Séance** tab → pick a table → enter the key → **Summon**. Eye icons reveal one field (fetched live, not stored). The graph shows parents left and children right, dashed for implicit or missing, ochre for same-xmin rows.

Latency target (roadmap): p95 ≤ 2 s on S. The CLI prints `(N queries, M ms)`; please send me ~10 of those lines for different rows.

### 4.5 Testing against your own database

1. **Use a replica if you can.** Otherwise pick a quiet time.
2. Have a DBA create a read-only role (StrataDB never runs this itself):
   ```sql
   CREATE ROLE stratadb_ro LOGIN PASSWORD '…' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
   GRANT CONNECT ON DATABASE yourdb TO stratadb_ro;
   GRANT pg_read_all_data TO stratadb_ro;   -- PostgreSQL 14+
   ALTER ROLE stratadb_ro SET default_transaction_read_only = on;
   ALTER ROLE stratadb_ro SET statement_timeout = '30s';
   ```
3. Run `doctor` first, then `schema`. Then try `eras NAME --table schema.table` on **one** table with the default limits. Tables whose axis column has no index are skipped (not scanned) and say so.
4. While it runs you can watch its queries: `SELECT pid, state, query_start, left(query, 80) FROM pg_stat_activity WHERE application_name = 'stratadb';`

### 4.6 Measuring scan memory and speed

```bash
cargo build -p stratadb-cli --release
/usr/bin/time -l ./target/release/stratadb eras fixture --no-save --json /dev/null
# "maximum resident set size" = peak memory (bytes on macOS); "real" = wall time
```

For the flatness check (S vs. XS), load S into a second fixture database (`--size s`, about 10M rows, a few GB, 10–20 minutes) and run the same command against it. Memory should stay roughly the same: window summaries are bounded per column, and rows are never held beyond one window. Send me both `time -l` outputs.

---

## 5. CloudWatch testing

### 5.0 Try it first without AWS (fake CloudWatch, synthetic logs)

```bash
# Terminal 1: a fake CloudWatch Logs endpoint on 127.0.0.1:4599 with generated logs
cargo run -p stratadb-cw-mock --release

# Terminal 2: point StrataDB at it (fake credentials are used automatically)
export STRATADB_CW_ENDPOINT=http://127.0.0.1:4599
cargo run -p stratadb-cli -- cw groups --region us-east-1
cargo run -p stratadb-cli -- cw query --region us-east-1 --group /ecs/shop-web --group /ecs/shop-worker --since 6h
cd apps/desktop && npm run tauri dev      # the env var applies to the desktop app too
```

The fake server has three log groups (web JSON logs, a Celery worker with split tracebacks, a Lambda) and a database outage 3 hours ago, 20 minutes long. The UI shows an orange **mock endpoint · synthetic data** badge while `STRATADB_CW_ENDPOINT` is set. Only `http://127.0.0.1`, `localhost` or `[::1]` URLs are accepted. **Unset it** before using real AWS.

### 5.1 Read-only IAM policy

Attach this to the IAM user or role you test with. It grants read access only.

```json
{
  "Version": "2012-10-17",
  "Statement": [{
    "Sid": "StrataDBReadOnlyLogs",
    "Effect": "Allow",
    "Action": [
      "logs:DescribeLogGroups",
      "logs:FilterLogEvents",
      "logs:StartQuery",
      "logs:GetQueryResults",
      "logs:StopQuery"
    ],
    "Resource": "*"
  }]
}
```

You can narrow `Resource` to specific log-group ARNs. The three `*Query` actions are only needed for Logs Insights. `sts:GetCallerIdentity` (used by "Check access") needs no permission. StrataDB never calls `StartLiveTail`: follow mode polls FilterLogEvents instead. It also never sets `unmask`, so CloudWatch data-protection masking stays in place.

### 5.2 Credentials

Two ways, chosen per source.

**A. AWS profile / SSO (recommended).** StrataDB uses your normal AWS setup and stores no AWS secrets:

```bash
aws configure sso --profile stratadb-test    # or a profile in ~/.aws/credentials
aws sso login --profile stratadb-test
aws sts get-caller-identity --profile stratadb-test   # sanity check
```

**B. Paste access keys (desktop app).** In **Add CloudWatch source**, choose **Paste access keys** and paste the lines your AWS console or SSO portal ("Access keys" → "Option 1") gives you:

```bash
export AWS_ACCESS_KEY_ID="ASIA…"
export AWS_SECRET_ACCESS_KEY="…"
export AWS_SESSION_TOKEN="…"     # present for temporary (ASIA…) keys
```

- Also accepted: `set` / `$Env:` / `setx` lines, `~/.aws/credentials` style lines, `;`/`&&` chains, and pastes whose line breaks got lost. `AWS_REGION` / `AWS_DEFAULT_REGION` in the paste fills in the region.
- The box is masked (Show to check), never spell-checked. Below it you see the masked key id (`ASIA…MPLE`), temporary or long-lived, and whether a session token was found. The secret is never shown back.
- **Remember in the OS keychain** off (default): keys live in memory only and are gone when StrataDB quits; the source then shows "no access keys … Update keys". On: stored as one macOS Keychain item, service `stratadb`, account `aws:<source name>` (visible in Keychain Access).
- Keys are never written to config files, the local database or logs. Deleting the source removes the Keychain item.
- Temporary keys expire (1–12 h). When calls start failing with an expired-token error, use **Update keys** in the source header and paste fresh ones.
- Prefer temporary keys or a dedicated IAM user limited to the §5.1 policy. Do not paste root or admin keys.

Things to check with option B on a real account: save with remember off → **Check access** shows your identity; quit and reopen → the source asks for keys; save with remember on → it survives a restart, and Keychain Access shows `stratadb` / `aws:<name>`; delete the source → the Keychain item is gone; let a temporary token expire → the error offers **Update keys**.

You can rehearse option B without AWS against the mock (§5.0): any well-formed key works there, because the mock uses fake credentials; it shows the parsing, masking, remember-off restart behaviour and Update keys, not real authentication.

The CLI takes no pasted keys. It honours the standard environment variables, so `export AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… AWS_SESSION_TOKEN=…` in the shell and then `stratadb cw validate --region …` (without `--profile`) works.

### 5.3 CLI checks

```bash
unset STRATADB_CW_ENDPOINT
alias stratadb=./target/release/stratadb     # after: cargo build --release -p stratadb-cli

stratadb cw profiles
stratadb cw validate --profile stratadb-test --region eu-west-1
stratadb cw groups   --profile stratadb-test --region eu-west-1 --pattern api
stratadb cw query    --profile stratadb-test --region eu-west-1 --group /your/log/group --since 1h
stratadb cw query    --profile stratadb-test --region eu-west-1 --group /your/log/group --since 24h --level error --events 50
stratadb cw query    ... --pattern '?ERROR ?Exception'        # CloudWatch filter pattern (server side)
stratadb cw query    ... --json > result.json

# Logs Insights is billed per GB scanned: without --yes it only prints the estimate
stratadb cw insights --profile stratadb-test --region eu-west-1 --group /your/log/group --since 1h \
  --query 'fields @timestamp, @message | filter @message like /ERROR/ | limit 50'
stratadb cw insights ... --yes      # runs it, then prints the actual bytes scanned and cost
```

`--role-arn arn:aws:iam::123456789012:role/ReadLogs` assumes a role on top of the profile.

### 5.4 Desktop viewer checks

1. Sidebar → **Logs** → **Add CloudWatch source**: name, region, then either a profile (picked from `~/.aws/config`) or pasted access keys (§5.2 B), optional role ARN → **Save source**.
2. **Check access** (top right) shows the IAM identity and whether log groups can be listed.
3. Tick log groups on the left (searchable), pick a time range, optionally a filter pattern and "error +", then **Run**.
4. What you should see:
   - a volume histogram by level (click a bar to zoom into that time slice);
   - **Incidents**: errors grouped by identical signature (Python exception type + in-app frames, DB errors, Celery failures, timeouts), with count, last seen, a trend sparkline, and the request ids involved. Thousands of identical traces are **one** row;
   - **Events**: newest first, virtualized. Click a row for the full (redacted) record, its fields, and extracted ids. Click an id to pivot to every event with it (for example a whole request). **Reveal** shows one event unredacted;
   - **Patterns**: non-error messages grouped by template;
   - **Logs Insights**: a cost estimate first; it runs only after you tick "I understand … billed". The actual bytes scanned and cost are shown after the run;
   - **Follow**: polls every 5 s with a 5-minute overlap and event-id dedup; possible gaps (very late events) are shown, not hidden.
5. If a limit stops a query you get a **truncated** badge saying which limit, and the newest events are the ones kept.

### 5.5 Cost and limits

- FilterLogEvents (Run, Follow) has no per-GB scan charge, but it is rate-limited per account and region. StrataDB queries at most 3 log groups concurrently and retries throttling with backoff.
- Logs Insights is billed per GB scanned. The estimate is rough (CloudWatch reports only compressed `storedBytes`). The real number comes back after the query.
- Viewer limits: up to 20 log groups per query, 50,000 events, 128 MB of message text, 6 result sets kept in memory.

### 5.6 Please send me

The output of `cw validate`, a `cw query` summary (counts and incident titles; no raw messages), and anything that looked wrong in the UI. Redaction is best-effort, so double-check before pasting anything.

## 6. Desktop app

### 6.1 Run it

```bash
cd apps/desktop
npm ci                      # first time only
npm run tauri dev           # opens the StrataDB window (first build takes a few minutes)
```

The desktop app and the CLI share one local store and the same keychain entries, so connections saved in one show up in the other.

### 6.2 Connect by URL

1. Click **New connection** and keep the **Database URL** tab.
2. Paste the fixture URL:
   `postgres://stratadb_ro:stratadb_ro@localhost:54329/stratadb_fixture?sslmode=disable`
3. A preview appears under the box: host, database, user, sslmode, and "password: in URL". The password itself is never displayed.
4. Click **Connect** for a one-off session (nothing saved), or tick **Save this connection**, give it a name, and click **Save & connect**. With "Remember password" ticked, the password goes to the macOS Keychain (macOS may ask for permission); the URL itself is never stored.

Things that should be refused, with a clear message:
- `postgres://u@localhost/d?options=-c%20default_transaction_read_only%3Doff` (the `options` parameter is not allowed);
- `mysql://u@localhost/d` (wrong scheme);
- `postgres://localhost/d` (no user).

The **Fields** tab does the same with separate host, port, database, user and sslmode inputs.

### 6.3 What to check in a session

- **Safety tab:** five layers, all `ON` for `stratadb_ro`. Connect as `stratadb_gen` (the fixture owner) to see layer 1 turn `WARN`.
- **Schema tab:** 7 `shop.*` tables, with the filter (`/` to focus, ↑/↓ to move). `shop.order_items` shows its foreign key with dashed `not valid` and `no index` badges.
- **Dig Site tab:** empty until you click **Scan all tables** (it never draws invented strata). With the fixture (§4.1), the scan should draw boundaries in customers (4), orders (2), payments (1), events (1) and sessions (1), nothing in audit_log, and a fault tab **F1** above orders/payments at 2022-07-01. Progress shows the current table and window; **Cancel** stops between windows. Click a boundary for the evidence panel (claim, interval, refinement, before/after bars of hashed values or shapes, caveat codes); click **F1** for the fault; move the mouse for the dig line. **HTML** exports the self-contained report. Saved connections keep scan history ("saved reports…").
- **SQL guard tab:** type statements and see them accepted or rejected, offline.
- **Sidebar:** saved connections (key icon = password in keychain); delete asks for confirmation. Theme toggle at the bottom (system → light → dark).
- **Disconnect** closes the session's connection pool.

### 6.3a Dig Site without a database

On the start screen click **Try the Dig Site on synthetic data**, then **Run demo scan**. It generates the fixture tables in memory and runs the same engine; the header says **synthetic demo**. This demo is the only place value labels (like `PENDING`) appear; database scans show keyed hashes.

**Frame time (Phase 3 exit criterion, please measure):** above the strata, a small grey line reads `draw X ms (max Y ms over N frames, …)`. Move the mouse over the canvas for a few seconds (every move redraws), then send me that line, plus your window size. On this build machine (Linux, WebKitGTK, software rendering under Xvfb, debug build) it read `draw 1.0 ms (max 4.0 ms over 11 frames, 7 rows, 662×480 css px @1x)`.

**Cold start:** time from `open` (or `npm run tauri dev` finishing its build) to the window being interactive; a stopwatch is fine. Release build: `npm run tauri build`, then open the `.app` from `src-tauri/target/release/bundle/macos/`.

### 6.4 Frontend checks (no database needed)

```bash
cd apps/desktop
npm run typecheck && npm run lint && npm test && npm run build
cd src-tauri && cargo test
```

## 7. Reporting results back to me

Paste the command and its output, especially `doctor`, `eval`, `source stats`, and `/usr/bin/time -l` numbers. **Don't** paste real row values, real log messages, or credentials. StrataDB's own output is masked by default, but please double-check.
