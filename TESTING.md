# How to test StrataDB

This guide is for **you, the maintainer**. It covers the manual tests against a real PostgreSQL database and real AWS CloudWatch. It is updated at the end of every phase. A section marked *(planned)* describes commands that don't exist yet. Their exact names may change, and the phase report will say so.

**Current status: Phase 0. There is no code yet, so nothing below can be run today.**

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

## 4. PostgreSQL testing *(planned, from Phase 1)*

### 4.1 Synthetic fixture database (recommended first)

```bash
# Start a throwaway Postgres on localhost:54329 (data in a docker volume)
docker compose -f fixtures/docker-compose.yml up -d

# Generate the small dataset (~100k rows) with known injected defects.
# The generator refuses to run unless the host is localhost AND the database name starts with "stratadb_fixture".
cargo run -p stratadb-fixtures --release -- \
  --url postgres://stratadb_gen:stratadb_gen@localhost:54329/stratadb_fixture \
  --size xs --seed 42 --ground-truth fixtures/out/ground_truth.json
```

Sizes: `xs` (~100 MB, minutes) and `s` (~3 GB, longer). **Don't** generate `m` or `l` unless you decide to: `l` needs ~250 GB of disk.

To remove everything:
```bash
docker compose -f fixtures/docker-compose.yml down -v
```

### 4.2 Integration tests against the fixture

```bash
export STRATADB_TEST_PG_URL=postgres://stratadb_ro:stratadb_ro@localhost:54329/stratadb_fixture
cargo test --workspace --all-features -- --ignored
```

What these prove:
- a write attempt fails with SQLSTATE `25006` even with the internal SQL guard switched off (proves the DB-level read-only layers);
- `statement_timeout` and `lock_timeout` are set on every session;
- schema discovery returns the expected tables, FKs and indexes.

### 4.3 Manual checks with the CLI

```bash
# Add a connection (the password goes to the macOS Keychain, never to a file)
cargo run -p stratadb-cli -- conn add fixture --host localhost --port 54329 \
  --db stratadb_fixture --user stratadb_ro

# Safety report: read-only layers, role privileges, replica or primary, PG version
cargo run -p stratadb-cli -- doctor fixture

# Schema discovery
cargo run -p stratadb-cli -- schema fixture --json > schema.json
```

`doctor` should show every read-only layer as **ON**. If it shows any **WARN**, read the message before going further.

### 4.4 Phase 2 onward: era detection *(planned)*

```bash
cargo run -p stratadb-cli --release -- scan fixture --table public.orders --json > scan.json
cargo run -p stratadb-cli --release -- report fixture --html report.html
cargo run -p stratadb-cli --release -- eval fixture --ground-truth fixtures/out/ground_truth.json
```

`eval` prints precision and recall per defect type. Send me that output.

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
3. Run `doctor` first, then `schema`, then a `scan` on **one** table with the default limits.
4. While it runs you can watch its queries: `SELECT pid, state, query_start, left(query, 80) FROM pg_stat_activity WHERE application_name = 'stratadb';`

### 4.6 Measuring memory and speed yourself *(planned)*

```bash
/usr/bin/time -l cargo run -p stratadb-cli --release -- scan fixture --table public.orders --json > /dev/null
# "maximum resident set size" is the peak memory (in bytes on macOS)
cargo run -p stratadb-bench --release -- scan --url "$STRATADB_TEST_PG_URL" --out bench.json
```

---

## 5. CloudWatch testing *(planned, Phase 5b)*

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
      "logs:DescribeLogStreams",
      "logs:FilterLogEvents",
      "logs:GetLogEvents",
      "logs:StartQuery",
      "logs:GetQueryResults",
      "logs:StopQuery",
      "logs:StartLiveTail"
    ],
    "Resource": "*"
  }]
}
```

You can narrow `Resource` to specific log-group ARNs. `logs:StartLiveTail` is optional and only needed for live tail.

### 5.2 Credentials

StrataDB uses your normal AWS setup and stores no AWS secrets:

```bash
aws configure sso --profile stratadb-test    # or a profile in ~/.aws/credentials
aws sso login --profile stratadb-test
aws sts get-caller-identity --profile stratadb-test   # sanity check
```

### 5.3 Checks *(planned commands)*

```bash
# Add and validate the source
cargo run -p stratadb-cli -- source add cloudwatch cw-test --profile stratadb-test --region eu-west-1
cargo run -p stratadb-cli -- source validate cw-test      # permissions and reachability
cargo run -p stratadb-cli -- source discover cw-test      # log groups, retention, stored bytes

# Historical query (FilterLogEvents)
cargo run -p stratadb-cli -- events query cw-test --group /your/log/group --since 1h --limit 200

# Logs Insights: shows a cost upper-bound and asks before running
cargo run -p stratadb-cli -- events query cw-test --group /your/log/group --since 24h \
  --native 'fields @timestamp, @message | filter @message like /ERROR/ | limit 50'

# Incremental ingest, then restart recovery
cargo run -p stratadb-cli -- source ingest cw-test --group /your/log/group --since 6h
#   press Ctrl-C halfway, run the same command again, then:
cargo run -p stratadb-cli -- source stats cw-test         # counts, duplicates (should be 0), gaps

# Live tail (optional; billed per minute by AWS)
cargo run -p stratadb-cli -- events tail cw-test --group /your/log/group
```

What to check:
- `validate` reports exactly which permissions are missing, if any;
- the cost estimate appears **before** an Insights query runs;
- after the Ctrl-C restart, `stats` shows **0 duplicates**, and any gaps are listed explicitly;
- logs containing emails or tokens are masked in the output.

### 5.4 Cost

FilterLogEvents and Describe* calls are cheap. Logs Insights charges per GB scanned, and Live Tail charges per minute. Start with short time ranges on small log groups.

---

## 6. Desktop app *(planned, Phase 3+)*

```bash
cd apps/desktop
npm ci
npm run tauri dev          # development run
npm run tauri build        # local unsigned build (Phase 7)
```

---

## 7. Reporting results back to me

Paste the command and its output, especially `doctor`, `eval`, `source stats`, and `/usr/bin/time -l` numbers. **Don't** paste real row values, real log messages, or credentials. StrataDB's own output is masked by default, but please double-check.
