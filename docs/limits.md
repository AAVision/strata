# Honest limits

The UI links each caveat badge to its entry here. Codes are stable.

| Code | Limit |
|---|---|
| `ABSENCE_NOT_PROOF` | Not finding evidence (no log line, no child row, no boundary) does not show that something didn't happen. It may not have been recorded, may be outside retention, or may lie outside what was searched. |
| `LOGS_ONLY_WHAT_WAS_LOGGED` | Logs and traces show only what the application chose to log. StrataDB cannot know the exact code path, every record modified, unlogged transformations, or lineage that was never recorded. |
| `NO_CAUSES` | StrataDB reports co-occurrence and change, never historical causes. A boundary near a deploy-time incident is a co-occurrence. |
| `SAMPLED` | The result comes from a sample. See the scan's sampling mode, its bias note and the error bounds of the sketches used. |
| `STATS_STALE` | The window plan used `pg_stats`, which is only as current as the last ANALYZE. |
| `SNAPSHOT_DRIFT` | Windows were read in separate short transactions, so concurrent changes can appear inconsistently. |
| `AXIS_NOT_TIME` | The ordering axis is key order, not time. Positions are relative, and dates are not shown. |
| `UUIDV7_GENERATOR_TIME` | Time decoded from UUIDv7 is the generator's clock at ID creation, which may differ from insert time. |
| `XMIN_LAST_WRITER` | xmin identifies the transaction that wrote this row *version*, which may be an update rather than the insert. |
| `XMIN_HORIZON_OLD` | The row is older than the table's frozen horizon. Its XID may be reused, so transaction reconstruction is disabled. |
| `XMIN_BULK` | Many rows share this xmin (bulk load, restore or backfill). "Same transaction" carries no meaning about application behaviour. |
| `NO_COMMIT_TS` | `track_commit_timestamp` was off (or the XID is too old), so commit times are unavailable. Enabling it now does not recover past times. |
| `FK_UNINDEXED_NOT_CHECKED` | Child rows were not looked up because the FK column has no index and a lookup would scan the whole table. |
| `CLOCK_SKEW` | Log timestamps, database timestamps and ingestion times come from different clocks. Time-based links tolerate the configured skew, and skew beyond that can mislink. |
| `WEAK_ID` | The ID is low-entropy (e.g. a small integer), so a match may be coincidental across entity types. |
| `REDACTION_BEST_EFFORT` | Masking and redaction are pattern-based and can miss sensitive data. |
| `SOURCE_GAP` | The evidence source has a recorded gap (throttling, backpressure, retention, late arrivals beyond overlap, live-tail sampling). |
| `TRUNCATED` | A limit was hit (rows, events, time, API calls). The result is incomplete, and the limit is shown. |
| `MOCK_ONLY` | (docs) An adapter's behaviour has been verified only against mocks, not a live service. |
