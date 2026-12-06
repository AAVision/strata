# Prototype plan (de-risking spikes)

**Execution split:** Claude writes the prototype code and anything that runs without a database (P1's detectors on synthetic in-memory series; P3 entirely, since it uses a local mock server). Steps that need PostgreSQL (generating fixtures, P1's sampling-mode sweep, all of P2) are run by you with the commands handed over at that time.

These prototypes run at the start of the phase that needs them. Each one is throwaway code in `spikes/` (deleted or promoted afterwards), and each has a written result in `docs/performance/` or `docs/decisions/`.

## P1: Change-point detection (start of Phase 2)

**Questions:** can deterministic detectors find the injected defect families at useful precision and recall under the default Conservative sensitivity, using sampled windows? How much does sampling mode change that?

**Method:**
1. Generate fixture `XS` with 6 defect families × 3 strengths (strong, medium, weak) × 2 shapes (abrupt, gradual).
2. Implement PSI, set-difference, Jaccard on JSON keys, KS and PELT over WindowSummaries (Rust, no UI).
3. Sweep sensitivity × window count (64, 256, 1024) × sampling mode (sampled, tablesample 1%, exhaustive).
4. Measure precision, recall, localisation error, and queries issued per table.

**Exit criteria (proposed):**
- Strong abrupt defects: recall ≥ 0.95 and precision ≥ 0.9 at Conservative.
- Weak defects: there is no recall target, but precision ≥ 0.8 (prefer misses over noise).
- Clean control tables (no defects) produce zero boundaries in ≥ 95% of seeds.

If these aren't met, we report the gap and adjust detectors before building the full engine.

## P2: xmin analysis (start of Phase 4; a small part runs in Phase 1 to validate assumptions)

**Questions:** do the reliability rules in `seance-design.md` §3 classify rows correctly on real PostgreSQL behaviour? Which PG versions differ?

**Method:** in docker PG 14 and PG 18:
1. Insert rows in known transactions, record `pg_current_xact_id()` in the generator (generator side, a write connection to the fixture only), update some, and run `VACUUM FREEZE` on a subset.
2. Burn XIDs to force freezing (e.g. many tiny transactions, with `vacuum_freeze_min_age` lowered) and check `age(xmin)` vs. `age(relfrozenxid)`.
3. Simulate `pg_dump | pg_restore` (bulk xmin) and a backfill migration (bulk UPDATE).
4. With and without `track_commit_timestamp`: check what `pg_xact_commit_timestamp` returns or raises for fresh, old and frozen XIDs, and on a hot standby.
5. Measure the cost of transaction-mate search restricted to FK-linked rows on dataset `S`.

**Exit:** a classification-accuracy table per scenario, documented PG-version differences, and a confirmed list of what Séance must call "unusable". Any rule shown wrong is changed before Phase 4.

## P3: CloudWatch checkpoint and dedup (start of Phase 5b)

**Questions:** do overlap + event-ID dedup + gap detection guarantee "no silent loss" under late arrivals, pagination restarts, throttling and crashes?

**Method:**
1. A mock CloudWatch server (wiremock, awsJson 1.1) with scripted behaviour: events whose ingestion lags timestamps by a configurable distribution (including > overlap), throttling bursts, `nextToken` invalidation, and duplicate pages.
2. A model-based test: a reference model holding the "true" event set, and random interleavings of ingest, crash, restart and late arrivals.
3. Assert: every event is either stored exactly once or covered by a recorded `PossibleGap`; no duplicates; checkpoints never pass unstored events.
4. Measure memory of the seen-set at 1k, 10k and 100k events per minute.
5. **Optional real-account check (only with your go-ahead and a read-only IAM user):** a small log group with synthetic logs to confirm `ingestionTime` behaviour and Insights limits. It is not required for development.

**Exit:** the model-based test passes for 10k random schedules, and the memory figures are reported.
