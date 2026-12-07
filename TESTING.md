# How to test Strata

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
# The generator refuses to run unless the host is local AND the database name starts with "strata_fixture".
cargo run -p strata-fixtures --release -- \
  --url postgres://strata_gen:strata_gen@localhost:54329/strata_fixture \
  --size xs --seed 42
```

Expected: one line per table with its row count, then `ground truth: fixtures/out/ground_truth.json (11 defects, 238269 rows total)`. Seed 42 always gives the same data.

You can preview the ground truth without touching any database:
```bash
cargo run -p strata-fixtures --release -- --dry-run --ground-truth /tmp/gt.json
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
export STRATA_TEST_PG_URL=postgres://strata_ro:strata_ro@localhost:54329/strata_fixture
cargo test --workspace -- --ignored
```

Expected: `5 passed` across `strata-pg-connector` (4) and `strata-profiler` (1). They prove:
- `session_is_read_only_with_timeouts`: every transaction is READ ONLY, with statement_timeout 30s, lock_timeout 2s and application_name `strata`;
- `server_rejects_writes_even_without_the_guard`: `CREATE TABLE`, `CREATE TEMP TABLE` and `CREATE SEQUENCE` fail with SQLSTATE `25006` even when the SQL guard is bypassed;
- `cannot_switch_transaction_to_read_write`: a running transaction can't be switched to read-write;
- `statement_timeout_is_enforced`: a 2 s `pg_sleep` is cancelled by a 200 ms timeout;
- `discovers_fixture_schema`: all `shop` tables are found, and the `order_items → orders` FK is reported as NOT VALID.

If any fail, send me the full output.

### 4.3 Manual checks with the CLI

```bash
cargo build --release -p strata-cli
alias strata=./target/release/strata

# Save a connection from a URL (a password in the URL goes to the Keychain; the URL is not stored):
#   STRATA_URL='postgres://strata_ro:strata_ro@localhost:54329/strata_fixture?sslmode=disable' strata conn add fixture
# Or with fields. You'll be asked for the password (type: strata_ro);
# it goes to the macOS Keychain, never to a file. macOS may ask you to allow access.
strata conn add fixture --host localhost --port 54329 --db strata_fixture --user strata_ro --sslmode disable
strata conn list

# Safety report
strata doctor fixture
strata doctor fixture --json

# Schema discovery (saved to the local store unless --no-save)
strata schema fixture
strata schema fixture --json > /tmp/schema.json

# The SQL guard, offline (nothing is sent anywhere)
strata guard "SELECT count(*) FROM shop.orders"
strata guard "SELECT 1; DROP TABLE shop.orders"
strata guard "SELECT pg_terminate_backend(1)"

# Where the local store lives
strata store-path
```

What to expect:
- `doctor`: five layers, all `[ON  ]`, and exit code 0 (`echo $?`). There will be one warning, "Connected to a primary…", because the fixture is not a replica. Any `[WARN]` line gives exit code 3.
- `schema`: 7 tables under `shop.`. `shop.order_items` shows `1` in the "fk no index" column, which is deliberate.
- `guard`: the first statement prints `ACCEPTED` (exit 0); the other two print `REJECTED` with a reason (exit 2).

Try `strata doctor` with the owner account too, to see the warnings fire:
```bash
strata conn add fixture-owner --host localhost --port 54329 --db strata_fixture --user strata_gen --sslmode disable
strata doctor fixture-owner      # expect [WARN] on "1 role privileges" and exit code 3
```
Even as the owner, every Strata session is still read-only (layers 2–4).

### 4.3a Memory and speed of the local store (no database needed)

```bash
/usr/bin/time -l cargo run -q -p strata-bench --release -- store-insert --rows 200000
/usr/bin/time -l cargo run -q -p strata-bench --release -- store-insert --rows 2000000
```
Compare "maximum resident set size" between the two runs; it should stay roughly flat. Paste both outputs to me.

### 4.4 Era detection (Phase 2)

First, without any database (this is what I ran; it should match `docs/performance/eras-eval-2026-12-06.md`):

```bash
cargo run -p strata-cli --release -- eval --offline --seed 1 --seed 7 --seed 42 --seed 1234 --seed 99999 \
  --markdown /tmp/eval.md --html /tmp/eras-offline.html
open /tmp/eras-offline.html
```

Then against the fixture database you loaded in §4.1 (assumes a saved connection named `fixture` for the `strata_ro` role, §4.2):

```bash
# Same scoring, but every sample now comes from PostgreSQL through the read-only session
cargo run -p strata-cli --release -- eval --conn fixture --truth fixtures/out/ground_truth.json \
  --markdown /tmp/eval-db.md --html /tmp/eras-db.html

# Plain era scan of one table, then all tables
cargo run -p strata-cli --release -- eras fixture --table shop.orders
cargo run -p strata-cli --release -- eras fixture --html /tmp/eras.html --json /tmp/eras.json
```

What to expect: 9 era-detectable defects (D1–D9; D10 partial writes and D11 orphans are relationship checks, reported as out of scope), boundaries in customers, orders, payments, events and sessions, none in audit_log (the control table), and one cross-table fault on 2022-07-01 (orders + payments). The DB run differs from the offline run in one way you may notice: windows come from `pg_stats` histograms (the report says so), so boundaries can land in slightly different windows.

Please send me: both markdown files, and the stderr timing lines.

**Dig Site screen (2026-12-07).** After a scan: four summary cards (tables scanned, tables that changed, change points, changes across tables) and a clickable **Biggest changes** list. By default the strata show only tables that changed; **All**, **Skipped** and the search box filter further. Moving the mouse over the strata should feel instant: the strata are not redrawn on hover (the grey "draw … over N redraws" counter under the overview should not climb while you move the mouse). **Export** saves `strata-eras-<date>.html` to your Downloads folder and the notification shows the path (it used to fail with "invalid type: floating point … expected u64").

**CloudWatch favorites.** In a CloudWatch source, hover a log group and click its ☆; favorites are listed first under **Favorites** and **select favorites** ticks them all. They are kept per source on this computer (group names and sizes only). The same list appears in Séance's **Search CloudWatch**.

**Scan speed (2026-12-07 change).** Sampling is now batched: about 8 queries per table where there were about 2,050, and two tables are scanned at once. Results should be identical. To compare, note the time of a scan of the same database before and after updating. Each table's notes end with `N queries`, which should now be tens, not thousands. If a table's notes say "batched sampling was refused", tell me the reason shown: that table fell back to the old (slow) path.

### 4.4a Séance (Phase 4): the biography of one row

Run a Dig Site scan first (§4.4) so Séance can place the row in its eras, then:

```bash
# An order: customer parent, payment child (indexed), order_items NOT checked (no index on order_items.order_id)
cargo run -p strata-cli --release -- seance fixture shop.orders 123
# An order inside the partial-write window (2023-10-01..15): pick one from ground_truth.json → D10 affected_order_ids
cargo run -p strata-cli --release -- seance fixture shop.orders <id from D10>
# A session after the device change (UUIDv7 key)
cargo run -p strata-cli --release -- seance fixture shop.sessions <an id from: SELECT id FROM shop.sessions ORDER BY id DESC LIMIT 1>
cargo run -p strata-cli --release -- seance fixture shop.orders 123 --json > bio.json
```

What to expect:
- Fields are masked where the column name is sensitive (`email`, `phone`); other values pass through the best-effort redactor.
- `xmin … class BULK_LOADED`: the fixture is loaded with COPY, so neighbours share one xmin. That is the correct verdict, and it **suppresses transaction-mate claims**. Commit timestamps say "track_commit_timestamp is off" unless you enabled it.
- `Not checked: child shop.order_items … no index starts with (order_id)`. Séance never scans an unindexed relationship. So the D10 partial write is *not* flagged here; the report says why.
- `sibling check shop.payments`: about 95% of peers have a payment, so the Wilson lower bound stays under 0.95 and no claim is made.
- `era B1 after: follows after` for a row after a detected boundary.
- In the desktop app: **Séance** tab (⌘4) → type to search the table → enter the key → **Summon**. Expected:
  - A **summary** in sentences at the top. For example: "The row exists", "Belongs to customers 5", "Points to coupons 77, which does not exist", "Has 3 order_items row(s)", "Mentioned in 12 log line(s), 2 of them errors". Each line has a **why?** link to its evidence.
  - Tabs: **Timeline**, **Connections** (map and list), **Logs**, **Data** (masked; **reveal** one field at a time, fetched live, not stored) and **Details** (transaction-id reliability in plain words, comparison with similar rows, eras, tables not checked, evidence, limits).
  - **Open** on a connected row looks it up the same way. **Back** and the **Path** trail return.
  - A key that doesn't exist says so, and still shows log lines that mention it.
  - **Logs** lists matching lines from open log results (§5.7), and **Search CloudWatch for <key>** runs one from there (§5.7 B3).
  - **Health check** (2026-12-07): a banner under the summary ("2 things look wrong and 3 are unusual") and a first tab listing each finding in plain words. Each field is compared with the rest of its table using PostgreSQL's own column statistics (`pg_stats`, so run `ANALYZE` first): empty where almost every row is filled, a value none of the usual rows use (with the usual ones, masked for sensitive columns), numbers or dates outside the range of nearly all rows, rare values. It also flags placeholder text (`null`, `N/A`), stray or invisible spaces, dates in the future or before 1970, `updated_at` earlier than `created_at`, broken links, missing usual related rows, era conflicts, and other rows with the same email or username ignoring case (only when an index makes that cheap; otherwise it says it was skipped). On the fixture, try an order from the D10 window, a customer after the 2023 phone-format change, and `shop.orders` rows whose status has odd case.
  - **By any value** (toggle at the top right): paste an email, an order number or a UUID and press **Find rows**. Strata searches every table, but only indexed columns where the value fits the type, checking each lookup's cost first. Results are grouped by table, with **Open** for each row. Exact matches only. Expect it to find a customer by `email` (if it is indexed) and orders by id.
  - **Copy report** copies the row's summary, health check, links, timeline and masked fields as Markdown for a ticket.

Latency target (roadmap): p95 ≤ 2 s on S. The CLI prints `(N queries, M ms)`; please send me ~10 of those lines for different rows.

### 4.5 Testing against your own database

1. **Use a replica if you can.** Otherwise pick a quiet time.
2. Have a DBA create a read-only role (Strata never runs this itself):
   ```sql
   CREATE ROLE strata_ro LOGIN PASSWORD '…' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
   GRANT CONNECT ON DATABASE yourdb TO strata_ro;
   GRANT pg_read_all_data TO strata_ro;   -- PostgreSQL 14+
   ALTER ROLE strata_ro SET default_transaction_read_only = on;
   ALTER ROLE strata_ro SET statement_timeout = '30s';
   ```
3. Run `doctor` first, then `schema`. Then try `eras NAME --table schema.table` on **one** table with the default limits. Tables whose axis column has no index are skipped (not scanned) and say so.
4. While it runs you can watch its queries: `SELECT pid, state, query_start, left(query, 80) FROM pg_stat_activity WHERE application_name = 'strata';`

### 4.6 Measuring scan memory and speed

```bash
cargo build -p strata-cli --release
/usr/bin/time -l ./target/release/strata eras fixture --no-save --json /dev/null
# "maximum resident set size" = peak memory (bytes on macOS); "real" = wall time
```

For the flatness check (S vs. XS), load S into a second fixture database (`--size s`, about 10M rows, a few GB, 10–20 minutes) and run the same command against it. Memory should stay roughly the same: window summaries are bounded per column, and rows are never held beyond one window. Send me both `time -l` outputs.

---

## 5. CloudWatch and other log sources

### 5.0 Try it first without AWS (fake CloudWatch, synthetic logs)

```bash
# Terminal 1: a fake CloudWatch Logs endpoint on 127.0.0.1:4599 with generated logs
cargo run -p strata-cw-mock --release

# Terminal 2: point Strata at it (fake credentials are used automatically)
export STRATA_CW_ENDPOINT=http://127.0.0.1:4599
cargo run -p strata-cli -- cw groups --region us-east-1
cargo run -p strata-cli -- cw query --region us-east-1 --group /ecs/shop-web --group /ecs/shop-worker --since 6h
cd apps/desktop && npm run tauri dev      # the env var applies to the desktop app too
```

The fake server has three log groups (web JSON logs, a Celery worker with split tracebacks, a Lambda) and a database outage 3 hours ago, 20 minutes long. The UI shows an orange **mock endpoint · synthetic data** badge while `STRATA_CW_ENDPOINT` is set. Only `http://127.0.0.1`, `localhost` or `[::1]` URLs are accepted. **Unset it** before using real AWS.

### 5.1 Read-only IAM policy

Attach this to the IAM user or role you test with. It grants read access only.

```json
{
  "Version": "2012-10-17",
  "Statement": [{
    "Sid": "StrataReadOnlyLogs",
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

You can narrow `Resource` to specific log-group ARNs. The three `*Query` actions are only needed for Logs Insights. `sts:GetCallerIdentity` (used by "Check access") needs no permission. Strata never calls `StartLiveTail`: follow mode polls FilterLogEvents instead. It also never sets `unmask`, so CloudWatch data-protection masking stays in place.

### 5.2 Credentials

Two ways, chosen per source.

**A. AWS profile / SSO (recommended).** Strata uses your normal AWS setup and stores no AWS secrets:

```bash
aws configure sso --profile strata-test    # or a profile in ~/.aws/credentials
aws sso login --profile strata-test
aws sts get-caller-identity --profile strata-test   # sanity check
```

**B. Paste access keys (desktop app).** In **Add CloudWatch source**, choose **Paste access keys** and paste the lines your AWS console or SSO portal ("Access keys" → "Option 1") gives you:

```bash
export AWS_ACCESS_KEY_ID="ASIA…"
export AWS_SECRET_ACCESS_KEY="…"
export AWS_SESSION_TOKEN="…"     # present for temporary (ASIA…) keys
```

- Also accepted: `set` / `$Env:` / `setx` lines, `~/.aws/credentials` style lines, `;`/`&&` chains, and pastes whose line breaks got lost. `AWS_REGION` / `AWS_DEFAULT_REGION` in the paste fills in the region.
- The box is masked (Show to check), never spell-checked. Below it you see the masked key id (`ASIA…MPLE`), temporary or long-lived, and whether a session token was found. The secret is never shown back.
- **Remember in the OS keychain** off (default): keys live in memory only and are gone when Strata quits; the source then shows "no access keys … Update keys". On: stored as one macOS Keychain item, service `strata`, account `aws:<source name>` (visible in Keychain Access).
- Keys are never written to config files, the local database or logs. Deleting the source removes the Keychain item.
- Temporary keys expire (1–12 h). When calls start failing with an expired-token error, use **Update keys** in the source header and paste fresh ones.
- Prefer temporary keys or a dedicated IAM user limited to the §5.1 policy. Do not paste root or admin keys.

Things to check with option B on a real account: save with remember off → **Check access** shows your identity; quit and reopen → the source asks for keys; save with remember on → it survives a restart, and Keychain Access shows `strata` / `aws:<name>`; delete the source → the Keychain item is gone; let a temporary token expire → the error offers **Update keys**.

You can rehearse option B without AWS against the mock (§5.0): any well-formed key works there, because the mock uses fake credentials; it shows the parsing, masking, remember-off restart behaviour and Update keys, not real authentication.

The CLI takes no pasted keys. It honours the standard environment variables, so `export AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… AWS_SESSION_TOKEN=…` in the shell and then `strata cw validate --region …` (without `--profile`) works.

### 5.3 CLI checks

```bash
unset STRATA_CW_ENDPOINT
alias strata=./target/release/strata     # after: cargo build --release -p strata-cli

strata cw profiles
strata cw validate --profile strata-test --region eu-west-1
strata cw groups   --profile strata-test --region eu-west-1 --pattern api
strata cw query    --profile strata-test --region eu-west-1 --group /your/log/group --since 1h
strata cw query    --profile strata-test --region eu-west-1 --group /your/log/group --since 24h --level error --events 50
strata cw query    ... --pattern '?ERROR ?Exception'        # CloudWatch filter pattern (server side)
strata cw query    ... --json > result.json

# Logs Insights is billed per GB scanned: without --yes it only prints the estimate
strata cw insights --profile strata-test --region eu-west-1 --group /your/log/group --since 1h \
  --query 'fields @timestamp, @message | filter @message like /ERROR/ | limit 50'
strata cw insights ... --yes      # runs it, then prints the actual bytes scanned and cost
```

`--role-arn arn:aws:iam::123456789012:role/ReadLogs` assumes a role on top of the profile.

### 5.4 Desktop viewer checks

1. Left rail → **Logs & evidence** (scroll icon) → **Add CloudWatch source**, or **CloudWatch** on Home: name, region, then either a profile (picked from `~/.aws/config`) or pasted access keys (§5.2 B), optional role ARN → **Save source**.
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

- FilterLogEvents (Run, Follow) has no per-GB scan charge, but it is rate-limited per account and region. Strata queries at most 3 log groups concurrently and retries throttling with backoff.
- Logs Insights is billed per GB scanned. The estimate is rough (CloudWatch reports only compressed `storedBytes`). The real number comes back after the query.
- Viewer limits: up to 20 log groups per query, 50,000 events, 128 MB of message text, 6 result sets kept in memory.

### 5.6 Please send me

The output of `cw validate`, a `cw query` summary (counts and incident titles; no raw messages), and anything that looked wrong in the UI. Redaction is best-effort, so double-check before pasting anything.

### 5.7 Log files, Loki and OTLP files (desktop app)

All three use the same result view as CloudWatch (incidents, events, patterns, a volume chart you can brush to zoom), plus a **Database links** tab. Left rail → **Logs & evidence**, then **Log files**, **Grafana Loki** or **OTLP/JSON files**.

**A. Log files (no services needed).** Generate the synthetic application log that matches the fixture database:
```bash
cargo run -p strata-fixtures --release -- --logs /tmp/strata-logs   # no database needed
# wrote /tmp/strata-logs/app.log (20000 lines) and logs_truth.json
```
In **Log files**, paste `/tmp/strata-logs/app.log` (or the folder), choose the range **all** and **Max events 50,000**, then **Run query**. Expected: 20,000 events, one error incident (`POST /api/orders/<n>/pay …`), 3 patterns, and a volume chart spread over 2019–2025. Your own files work the same: plain text, JSON lines, or `.gz`, up to 200 paths.

**B. Link the ids to the fixture database.** Connect to the fixture (§6.2) in the same window, return to the log result, open **Database links**, pick the fixture session and click **Link to database**. `order_id` and `customer_id` are mapped to `shop.orders` and `shop.customers` (the box above the graph says how: here **by foreign key**); each lookup is an indexed key query in a read-only transaction. Expected: most ids exist, a few hundred `order_id`s are **absent** (the log generator deliberately mentions orders that were never written; `logs_truth.json` lists them), and ids below 6 digits are marked **weak** (a small number could be a coincidence). Then summon one of the absent or existing orders in **Séance**: its **Mentioned in logs** section should list the matching lines (also for an absent order).

**B2. CloudWatch → your database (the data journey).** The same **Database links** tab is on every CloudWatch result. With a database session open: run a CloudWatch query, open **Database links**, **Link to database**. Read the box above the graph first:
- *Id kinds mapped to tables*: each id kind found in the logs, the table and column it was matched to, and how. Strata tries, in order: a foreign key column with that name anywhere in the schema (`buyer_id → accounts`), then a table named after it (`order → orders`, `category → categories`, `OrderItems`, `tbl_order`). When the logs carry UUIDs but the primary key is an integer, a unique UUID or public-id column (`public_id`, `uuid`, `external_id`, `*_number`, `code`, `slug`) is used instead.
- *Id kinds with no matching table*: names it could not place. If one of yours is here, tell me the log key and the table it should map to.
- *Lookups that failed*: e.g. a permission error on one table. Those ids are left out, not counted as absent.

Recognised id spellings: `order_id`, `orderId`, `OrderID`, `order_uuid`, `orderItemId` (→ `order_item`), `{"order": {"id": 5}}`, and `order_id=5` / `"orderId": 5` inside message text. Request, trace and span ids are not treated as rows.

**B3. Séance → CloudWatch.** Summon a row with a single-column key. Under **Mentioned in logs**, **Search CloudWatch for <key>**: pick the source, tick log groups, choose 24h / 7d / 30d, **Search**. It runs a CloudWatch query filtered server-side to events containing the key (at most 5,000 events; CloudWatch bills the data scanned), then re-summons the row and lists the matching events. Integer keys are only matched through ids that map to this table; UUIDs and other long keys are also matched anywhere in the text.

**C. Grafana Loki (your own or a throwaway one).** A throwaway Loki on Docker (I haven't run this one myself):
```bash
docker run -d --name strata-loki -p 3100:3100 grafana/loki:latest
# push the first 2,000 lines of app.log, stamped over the last two hours (Loki rejects old timestamps)
jq -R -s --arg now "$(date +%s)" 'split("\n") | map(select(length > 0)) | .[:2000] | to_entries
  | {streams: [{stream: {job: "app"}, values: map([((($now|tonumber) - 7200 + .key*3) * 1000000000 | tostring), .value])}]}' \
  /tmp/strata-logs/app.log \
  | curl -s -H 'Content-Type: application/json' --data-binary @- http://localhost:3100/loki/api/v1/push
```
In **Grafana Loki**: base URL `http://localhost:3100`, selector `{job="app"}`, range **6h**, **Run query** → about 2,000 events. Things to check: a wrong selector gives Loki's error message, not a crash; a token over `http://` to a non-local host is refused before any request; the token field is empty again after you leave the screen (it is never saved). Only GET requests to `/ready`, `/loki/api/v1/labels`, `/label/<name>/values`, `/index/stats` and `/query_range` are made. Remove it with `docker rm -f strata-loki`.

**D. OTLP/JSON files.** If you run an OpenTelemetry Collector with the `file` exporter (JSON encoding), point **OTLP/JSON files** at its output. Log records and spans become events; trace and span ids become pivots. Protobuf-encoded files are not read.

## 6. Desktop app

### 6.1 Run it

```bash
cd apps/desktop
npm ci                      # first time only
npm run tauri dev           # opens the Strata window (first build takes a few minutes)
```

The desktop app and the CLI share one local store and the same keychain entries, so connections saved in one show up in the other.

### 6.2 Connect by URL

1. On Home click **Connect** (or left rail → **Databases** → **New connection**) and keep the **Database URL** tab.
2. Paste the fixture URL:
   `postgres://strata_ro:strata_ro@localhost:54329/strata_fixture?sslmode=disable`
3. A preview appears under the box: host, database, user, sslmode, and "password: in URL". The password itself is never displayed.
4. Click **Connect** for a one-off session (nothing saved), or tick **Save this connection**, give it a name, and click **Save & connect**. With "Remember password" ticked, the password goes to the macOS Keychain (macOS may ask for permission); the URL itself is never stored.

Things that should be refused, with a clear message:
- `postgres://u@localhost/d?options=-c%20default_transaction_read_only%3Doff` (the `options` parameter is not allowed);
- `mysql://u@localhost/d` (wrong scheme);
- `postgres://localhost/d` (no user).

The **Fields** tab does the same with separate host, port, database, user and sslmode inputs.

### 6.3 What to check in a session

- **Safety tab:** five layers, all `ON` for `strata_ro`. Connect as `strata_gen` (the fixture owner) to see layer 1 turn `WARN`.
- **Schema tab:** 7 `shop.*` tables, with the filter (`/` to focus, ↑/↓ to move). `shop.order_items` shows its foreign key with dashed `not valid` and `no index` badges. Switch **List → Map**: one card per table, arrows child → parent; the `order_items → orders` arrow is red and dashed (no index, NOT VALID). Click a card to dim everything but its neighbours and open its details on the right (drag the edge to resize). The choice of List or Map is remembered.
- **Dig Site tab:** empty until you click **Scan all tables** (it never draws invented strata). With the fixture (§4.1), the scan should draw boundaries in customers (4), orders (2), payments (1), events (1) and sessions (1), nothing in audit_log, and a fault tab **F1** above orders/payments at 2022-07-01. While it runs, the loader shows four steps (**Read the schema → Sample each table → Compare over time → Save the report**), the tables done out of the total, change points found so far, elapsed time and, after the first few tables, an estimate of time left. **Reading now** lists the tables being sampled (two at a time) with their slice progress; **Done** lists finished tables with "N change points", "no change" or the reason a table was skipped, in plain words. **Cancel** stops between windows. After the scan, a **How to read the Dig Site** card explains the drawing and the terms (era, change point, gradual change, one-off oddity, shared change); close it and it stays closed. **Start here** lists the clearest changes as sentences ("In orders, between 2022-06-30 and 2022-07-01: currency started holding a different mix of values…"). Click a boundary for the side panel. It is written for people, with no codes or statistics: a date, how sure Strata is ("very likely real"), **In plain words**, **What to check next** (naming the other tables of a shared change), then **What changed, column by column** with **Before** and **After** lists. Values show as the real values (for example "paid" → "PAID"), not `#24f8a179` codes: Strata reads the rows around the change live, hashes them with the scan's key and matches. They are shown only there and never saved. Formats read "written like abc → ABC", number sizes "thousands → hundreds", JSON "has the field customer → email". Without a keychain key, or for a report from another database, it says the values cannot be shown. Click **F1** for the shared change; move the mouse for the dig line. Scroll over the strata to zoom the time axis (tick labels go from years to months to days), drag to pan, or drag on the **overview** strip below to choose a range; **Reset zoom** or a double-click returns to the full range. Gutter labels stay put while zoomed; position-axis tables (like `order_items`) don't zoom. **HTML** exports the self-contained report. Saved connections keep scan history ("saved reports…").
- **SQL guard tab:** type statements and see them accepted or rejected, offline.
- **Navigation:** the left rail switches between Home, Databases (with a badge for open sessions), Logs & evidence and the Demo workspace; the second column lists that area's items (saved connections with a key icon when the password is in the keychain; delete asks for confirmation) and can be resized by dragging its edge or hidden with ⌘B. ⌘1–⌘6 switch session tabs. ⌘K opens the command palette: type `loki`, `orders`, a saved connection name or `dark` and press Enter. Theme button at the bottom of the rail (system → light → dark).
- **Disconnect** closes the session's connection pool.

### 6.3c Migrate tab (⌘5): any column, and emails

Strata never changes your database here either: it finds, measures and writes SQL that **you** review and run. The switch at the top right chooses **Any column** (the column spider, below) or **Emails** (email-specific cleaning rules, after it).

**Any column (column spider).** For the "same data in many teams' columns, values don't agree" problem.

1. **Pick** the column you trust (search by table or column name). Options: the longest single read (default 10 minutes; full reads can take long on big tables) and whether to look inside JSON.
2. **Spider.** Five stages with live progress: read the original; open JSON columns; sample the first 2,000 rows of every text, number and id column (batched, the original is read once per 60 candidates); **read every row** of each place that shares values; compare copies with **their own row** where a foreign key leads to the original's table (or it is the same table). **Cancel** stops between queries. Read-only, but full reads load the database: use a replica or quiet hours for big ones.
3. **Analysis.** Cards: places with copies (and in how many tables), values written differently, values not in the original, stale copies (disagree with their own row). **The original itself** says whether the trusted column is inconsistent too. Every copy has a colored bar: identical / extra spaces / different upper/lower case / different format (punctuation) / not in the original / blank / no value. Open one for exact counts per kind, **examples** (live, screen only) as "here → the original's value", and the own-row comparison with examples of stale values. Places that share only a few values are collapsed at the bottom (probably unrelated). **Export report** saves a self-contained HTML file with counts only to Downloads.
4. **Fix.** Per copy, Strata suggests: **Copy from its own row** (linked copies, also fixes stale values), **Align to the original** (gives values written differently the original's exact spelling, only where exactly one original value fits), **Link to the original row** (JSON or tables without a key), or **Leave alone**. A linked copy where more than 20% of rows disagree with their own row is treated as a different field (for example a backup address) and only gets Align. Choose which differences Align fixes and whether to clean the original too, then **Build the plan**: exact counts, "left for a person" with **Copy query**, the rules check, the four files and **Save the files**.

On the fixture: pick `shop.customers.email`. The fixture keeps few copies, so expect a short list: that is a correct result, not an error. The best test is your own database: please send me the analysis cards, the list of copies with their kinds, and how long the spider took (top of the analysis).

The engine can also run from the terminal (read-only): `STRATA_TEST_PG_URL=… cargo test -p strata-migrate --test live -- --ignored --nocapture` prints the spider's copies and a plan for `shop.customers.email`.

Test the generated SQL exactly as for emails below (a copy of the database, dry run, migrate, run twice to see it refuse, rollback).

**Emails.**

1. **Find** → **Find email columns**. Expect name matches (`shop.customers.email`), text columns whose sampled values are addresses, and JSON keys (for example `payload → customer.email`). Columns like `email_verified` or `email_status` are listed but not ticked, with a note.
2. **Measure.** The **rules check** runs first and must pass ("your PostgreSQL … and Strata agree on all N checks"). If it fails, exporting is blocked: please send me the table it shows. **Measure all** counts every row exactly (one read-only pass per place; 30 s limit per query). Open a place to see counts per kind of mess, and **examples** to see real values before → after (on screen only).
3. **Choose** the column to keep (Strata suggests one ★). Every other place gets an action Strata suggests from the schema, and you can change it: **Clean in place**, **Link by address** (adds a column pointing to the kept row), **Compare (already linked)** for tables with a foreign key to it, with the option to fill empty kept addresses, or **Leave alone**.
4. **Build the plan.** Every number comes from read-only counts. **Left for a person** lists what is never changed (two addresses in one field, invalid values, duplicate accounts after cleaning, unmatched links), each with **Copy query** to list the rows. Preview the four files, then **Save the files** (enabled only after the rules check passes) writes `README.md`, `1-dry-run.sql`, `2-migrate.sql` and `3-rollback.sql` to `Downloads/strata-email-migration-<id>/`.

To test the SQL safely, connect Strata to a **copy** of the fixture database (the plan's counts must come from the database you run it on), then run the files with the owner role:

```bash
# 1. Make the copy, 2. connect Strata to it (strata_ro) and build + save the plan there, 3. run:
export OWNER=postgres://strata_gen:strata_gen@localhost:54329
psql "$OWNER/postgres" -c 'CREATE DATABASE strata_fixture_copy TEMPLATE strata_fixture'   # nobody may be connected to strata_fixture
psql "$OWNER/strata_fixture_copy" -f 1-dry-run.sql   # prints counts, rolls back
psql "$OWNER/strata_fixture_copy" -f 2-migrate.sql    # applies; stops if any count differs
psql "$OWNER/strata_fixture_copy" -f 3-rollback.sql   # undoes from the backup tables
```

Run the migration twice: the second run must stop with "The data changed since the preview; nothing was applied" (the first run changed the data). Also check `SELECT count(*) FROM shop."_strata_<id>_step1"` matches the preview.

The rules check and a plan of the fixture can also run from the terminal (read-only): `STRATA_TEST_PG_URL=postgres://strata_ro:strata_ro@localhost:54329/strata_fixture cargo test -p strata-migrate --test live -- --ignored --nocapture`.

Please send me: the rules-check line, the plan's step counts, and the dry-run output.

### 6.3a The demo workspace (no database)

On Home click **Open the demo** (or the flask icon in the left rail). Three screens, all generated in memory:
- **Schema map**: the fixture's 7 tables and 3 foreign keys, List and Map.
- **Logs → rows**: **Generate 20,000 lines**, then **Database links → Link to database**. Expected: about 30,000 links, a few hundred absent rows in red on the `order_id → shop.orders` edge, every id marked weak (fixture ids are small).
- **Dig Site**: below.

In the demo **Dig Site**, click **Run demo scan**. The same loader runs with three steps (the demo is never saved). It generates the fixture tables in memory and runs the same engine; the header says **synthetic demo**. This demo is the only place value labels (like `PENDING`) appear; database scans show keyed hashes.

**Frame time (Phase 3 exit criterion, please measure):** under the overview strip, a small grey line reads `draw X ms (max Y ms over N frames, …)`. Move the mouse over the canvas for a few seconds (every move redraws), then send me that line, plus your window size. On this build machine (Linux, WebKitGTK, software rendering under Xvfb, debug build) it read `draw 1.0 ms (max 4.0 ms over 11 frames, 7 rows, 662×480 css px @1x)`.

**Cold start:** time from `open` (or `npm run tauri dev` finishing its build) to the window being interactive; a stopwatch is fine. Release build: `npm run tauri build`, then open the `.app` from `src-tauri/target/release/bundle/macos/`.

### 6.3b Notifications and keychain prompts

- **Notifications:** every error (any screen, including CloudWatch and Follow polling) shows a red toast that stays until dismissed; finished work (connect, safety check, Dig Site scan, Séance, log and CloudWatch queries, Logs Insights, linking, report export) shows a green toast for a few seconds with a short result, e.g. "CloudWatch query finished · 5,456 events · 0.8 s". The bell in the left rail counts unread ones (red if any is an error) and keeps the last 100. Every notification is also sent to macOS Notification Center, whether or not Strata is in front (macOS asks for permission once, at startup). The bell panel has **Also show as system notifications** (on by default) and **Send test**. In a development build (`npm run tauri dev`) macOS lists these notifications under the terminal app that started Strata, so allow notifications for that app in System Settings → Notifications; the built app (`npm run tauri build`) appears as Strata. Focus / Do Not Disturb hides them. Quick check without services: Logs & evidence → Log files → a path that doesn't exist → Run (red toast); Demo → Logs → rows → Generate (green toast).
- **Keychain prompts:** each saved secret (database password, pasted AWS keys, the hash key) is now read from the keychain at most once per app launch, so macOS asks at most once per item per launch (choose **Always Allow**). A development build gets a new code signature on every rebuild, so after `npm run tauri dev` rebuilds, macOS may ask once more; a signed release build keeps "Always Allow". Connecting a saved connection that has no stored password now offers **Remember in the OS keychain** (saved only if the connection succeeds).

### 6.4 Frontend checks (no database needed)

```bash
cd apps/desktop
npm run typecheck && npm run lint && npm test && npm run build
cd src-tauri && cargo test
```

## 7. Reporting results back to me

Paste the command and its output, especially `doctor`, `eval`, `source stats`, and `/usr/bin/time -l` numbers. **Don't** paste real row values, real log messages, or credentials. Strata's own output is masked by default, but please double-check.
