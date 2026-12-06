# Evidence sources: trait, model, ingestion and checkpoints

> **Implementation status (2026-12-06).** Built: the normalized model, the `EvidenceSource` trait, log parsing (JSON / Lambda / plain), built-in ID extraction, redaction, multi-line joining, incident fingerprinting and grouping, message patterns (crates `evidence-sources`, `incidents`), and the CloudWatch adapter with an interactive viewer (`source-cloudwatch`, desktop Logs mode, `stratadb cw`).
> Not yet built: persistent ingestion into SQLite with checkpoints across restarts (the viewer keeps results in memory; follow mode keeps its overlap/dedup state in memory), user-defined field mappings and ID rules, the file / Grafana / Loki / OTel adapters, and correlation with database rows (Phase 5e).
> Deviation: follow mode polls `FilterLogEvents` with an overlap window and event-id dedup instead of `StartLiveTail` (cheaper, works with the same read-only permissions, and testable against a mock).
> Known limit: CloudWatch filter patterns match single log events, so a server-side pattern can drop the continuation lines of a split stack trace. Use the level filter (applied after joining) when you need whole traces.

## 1. Normalized event

```rust
pub struct EvidenceEvent {
    pub source_id: SourceId,
    pub source_type: SourceType,                 // Files | CloudWatch | Grafana | Loki | Otlp | …
    pub event_id: EventId,                       // source-scoped
    pub event_id_kind: EventIdKind,              // Native (CW eventId, OTLP record index) | Synthesized (stable hash of raw_ref + line hash)
    pub timestamp: Timestamp,                    // UTC, ns precision
    pub timestamp_provenance: TsProvenance,      // Field(name) | IngestionTime | FileOrder | Inferred
    pub ingestion_time: Option<Timestamp>,
    pub level: Option<Level>,                    // normalized: Trace..Fatal
    pub level_raw: Option<CompactString>,
    pub message: Message,                        // in memory only by default; bounded (default 64 KB, truncation flagged)
    pub structured_fields: serde_json::Value,    // depth ≤ 16, ≤ 256 keys, ≤ 64 KB serialized
    pub raw_ref: RawRef,                         // pointer to the original
    pub extracted_ids: SmallVec<[ExtractedId; 4]>,
}

pub enum RawRef {
    File       { file_id: FileId, byte_offset: u64, byte_len: u32, gz_member: Option<u32> },
    CloudWatch { account: String, region: String, group: String, stream: String, event_id: String, ts_ms: i64 },
    Loki       { datasource: DsRef, stream_labels_hash: u64, ts_ns: i128, line_hash: u64 },
    Otlp       { origin: OtlpOrigin, resource_idx: u32, scope_idx: u32, record_idx: u32 },
}

pub struct ExtractedId { pub kind: IdKind, pub value: CompactString, pub rule_id: RuleId, pub provenance: IdProvenance, pub confidence: f32 }
pub enum IdKind { Request, Trace, Span, Task, Entity { name: CompactString } }
```

**Persistence default:** events are stored as an index: ids, timestamps, level, fingerprint, message *template* (literals replaced by placeholders), extracted IDs and `raw_ref`. The full message is re-fetched on demand through `raw_ref`. Storing redacted messages is an opt-in per source. See `local-store.md`.

## 2. The trait

Async functions in traits are not object-safe, and the engine needs `Box<dyn EvidenceSource>` for runtime-configured sources. The trait therefore returns boxed futures. The cost is negligible next to I/O.

```rust
pub trait EvidenceSource: Send + Sync {
    fn descriptor(&self) -> &SourceDescriptor;      // id, type, display name, config version
    fn capabilities(&self) -> &Capabilities;

    /// Credentials, permissions, reachability. Read-only calls only.
    fn validate<'a>(&'a self, cx: &'a SourceCx) -> BoxFuture<'a, Result<ValidationReport, SourceError>>;

    /// Log groups/streams, files, datasources, label sets.
    fn discover<'a>(&'a self, cx: &'a SourceCx) -> BoxFuture<'a, Result<Vec<StreamInfo>, SourceError>>;

    /// Never runs the query. Returns Exact | UpperBound | Unknown with provenance.
    fn estimate_cost<'a>(&'a self, req: &'a QueryRequest, cx: &'a SourceCx) -> BoxFuture<'a, Result<CostEstimate, SourceError>>;

    /// Historical query. Events go into the caller's bounded sink (backpressure).
    /// Returns when done, cancelled, or a limit was hit. Never drops events silently.
    fn query<'a>(&'a self, req: QueryRequest, sink: EventSink, cx: &'a SourceCx) -> BoxFuture<'a, Result<QueryOutcome, SourceError>>;

    /// Only if capabilities.live_tail.
    fn live_tail<'a>(&'a self, req: TailRequest, sink: EventSink, cx: &'a SourceCx) -> BoxFuture<'a, Result<TailOutcome, SourceError>>;

    /// Re-read one original event for display (subject to redaction).
    fn fetch_raw<'a>(&'a self, r: &'a RawRef, cx: &'a SourceCx) -> BoxFuture<'a, Result<Option<RawEvent>, SourceError>>;
}

pub struct SourceCx { pub cancel: CancellationToken, pub budget: MemoryGrant, pub secrets: SecretResolver, pub clock: Clock, pub metrics: SourceMetrics }
pub type EventSink = tokio::sync::mpsc::Sender<EventBatch>;   // bounded; batch ≤ 1024 events or ≤ 4 MB

pub struct QueryRequest {
    pub streams: Vec<StreamSelector>,
    pub time_range: TimeRange,
    pub filter: CommonFilter,            // time, level ≥, text contains, field equals (AND)
    pub native: Option<NativeQuery>,     // Logs Insights / LogQL / … passed through verbatim
    pub limits: QueryLimits,             // max events, max bytes, max duration, max API calls
    pub resume: Option<Checkpoint>,
}

pub struct QueryOutcome { pub checkpoint: Checkpoint, pub stats: QueryStats, pub completeness: Completeness, pub warnings: Vec<SourceWarning> }
pub enum Completeness { Complete, TruncatedByLimit { limit: LimitKind }, Cancelled, PartialWithGaps { gaps: Vec<TimeRange> } }
```

**Capabilities:** `historical_query`, `live_tail`, `full_text_search`, `native_query`, `supports_pagination`, `supports_time_range` and `rate_limited` (bools), plus `RateHints { max_rps, max_concurrent }`, `max_results_per_query: Option<u32>`, `max_time_range: Option<Duration>` and `native_query_language: Option<&'static str>`. The UI hides or disables anything an adapter lacks, and the engine checks capabilities before calling (calling `live_tail` on a non-tail source is a programming error caught in contract tests).

**Common filter translation:** each adapter implements `translate(&CommonFilter) -> Translation { native: …, residual: CommonFilter }`. Whatever the backend can't express is applied client-side as the residual, and the UI shows "filtered locally after fetch", which matters for cost. We don't pretend one universal query language exists.

**No external plugin API in v1 (ADR-0008).** The object-safe trait plus serde-able request/outcome types keep the door open for a subprocess or WASM host later.

## 3. Contract test suite

`evidence_sources::contract::run_all(factory)` is a shared async test suite that every adapter must pass against its mock or fixture backend:

- events arrive ordered by timestamp within a stream, or the adapter declares that it is unordered;
- running with a sink of capacity 1 and a slow consumer keeps memory bounded and loses no events;
- cancelling mid-query returns `Cancelled` promptly (< 1 s) with a checkpoint that resumes without loss;
- resuming from every intermediate checkpoint yields the same event set (dedup applied);
- a query never emits more events than `limits.max_events` and reports truncation when it stops;
- `estimate_cost` makes no data-reading calls;
- the declared capabilities match the observed behaviour;
- hostile input (huge lines, deep JSON, invalid UTF-8) produces bounded, flagged events and no panic.

## 4. Ingestion pipeline and backpressure

```text
adapter task ──(bounded mpsc, 8 batches)──► normalize + field-map + ID extract (rayon pool, bounded)
            ──(bounded mpsc)──► fingerprint/incidents ──(bounded)──► store writer (batched txns)
```

Every channel is bounded. When the store writer is slow, backpressure propagates up to the adapter, which stops paging or reading. For live tail, where the backend pushes, an overflow is never dropped silently. The adapter records a `Gap { from, to, reason: Backpressure }` and, if the source supports historical queries, schedules a backfill for that gap.

## 5. Checkpoints and dedup

A checkpoint is `{ source_id, stream_key, position: AdapterSpecific, high_water_ts, written_at }`. It is persisted in the same SQLite transaction as the events it covers, so a crash can never advance a checkpoint past events that weren't stored.

| Adapter | Position | Dedup key |
|---|---|---|
| Files (plain) | `(file_identity, byte_offset, line_no)`; identity = `(dev, inode)` on Unix, `(volume serial, file index)` on Windows, plus a fingerprint of the first 1 KB to detect inode reuse and truncation | `(file_identity, byte_offset)` |
| Files (gz) | gz is not seekable: rotated gz files are treated as immutable and recorded `complete` with a content hash. A partially read gz restarts from the beginning, skipping events below the recorded offset | `(content_hash, decompressed_offset)` |
| CloudWatch | per `(account, region, group)`: `high_water_ts`, `overlap`, `nextToken` (only valid for the in-progress page sequence) | CW `eventId` (native, unique per group) |
| Loki | per stream selector: `last_ts_ns` + the set of line hashes at exactly `last_ts_ns` | `(labels_hash, ts_ns, line_hash)` |
| OTLP file | `(file_identity, line_no)` for NDJSON; `(file_identity, record_idx)` for JSON | `(file_identity, resource/scope/record idx)` |

### CloudWatch: late arrivals without silent loss

- `FilterLogEvents` filters by **event timestamp**, but events become visible by **ingestion time**. Events can be ingested with timestamps in the past (AWS accepts events up to 14 days old), so a naive "since last timestamp" cursor loses late events.
- **Overlap window:** each incremental pass queries `[high_water_ts − overlap, now − settle]`. The overlap default is 5 min, and it is adaptive: it widens to the observed p99.9 of `ingestionTime − timestamp`, measured per group. `settle` (default 30 s) avoids chasing the moving edge.
- **Bounded seen-set:** event IDs seen in the last `overlap + settle` are kept in a time-bucketed set, both in memory and in SQLite, and pruned as the window moves. The memory cap is configurable. If it's exceeded, the overlap is narrowed and a warning is recorded.
- **Detecting loss beyond the overlap:** any event whose `ingestionTime − timestamp` exceeds the current overlap is evidence that earlier late events may have been missed. We record a `PossibleGap` warning for that range, and if the user enabled it, schedule a "late sweep" that re-queries the range.
- **Throttling:** we use the SDK retry config (adaptive mode) plus our own token bucket per (account, region), below the user-configured TPS. `ThrottlingException` triggers exponential backoff with full jitter. Throttle counts are shown per source.
- **Logs Insights:** `StartQuery` → poll `GetQueryResults` with backoff → `StopQuery` on cancel. Results are capped at 10,000 rows per query. When a result hits the cap, the time range is split in half recursively, down to a minimum span, after which the result is reported `TruncatedByLimit`. Insights has no pre-execution scan estimate, so cost estimates are an **upper bound** from the log group's `storedBytes` scaled by time-range overlap with retention, and the pricing per GB is user-configurable. Both facts are shown before running.
- **Live tail:** `StartLiveTail` sessions are time-limited by AWS and may sample under high volume. Reconnection uses a historical backfill for the disconnected interval, and sampling notices are surfaced as gaps.

Exact quotas and prices are not hard-coded. They're configurable defaults, checked against AWS docs during Phase 5b.

## 6. Field mapping and ID extraction

- **Auto-detection** samples up to 1000 events and proposes mappings: timestamp (name and format candidates: RFC 3339, epoch s/ms/µs/ns, common log formats), level and message. It also suggests ID fields by name (`request_id`, `trace_id`, `traceId`, `span_id`, `task_id`, `celery_task_id`, `*_id`) and value shape (UUID, 32-hex trace id, 16-hex span id). Each suggestion shows hit rate, examples (redacted) and confidence. Nothing is applied until the user confirms it.
- **User rules:** `Regex { pattern, group, id_kind }` (regex crate: linear time, no backtracking blowups) or `JsonPath { path, id_kind }` (a restricted subset: dotted paths and `[*]`, no filters). Rules are versioned. Changing a rule marks existing extractions stale and offers re-extraction.
- **Weak IDs:** values with low entropy (integers under 6 digits, for example) are flagged weak. Links built on them carry a collision caveat, and the user can require field-qualified matching (log field `order_id` ↔ column `orders.id` only).

## 7. Cross-source dedup

Two events are merged only when a **source-native event identity** proves they are the same event, for example the same CloudWatch `eventId` reached both directly and through a Grafana CloudWatch datasource, or an explicit event UUID field the user declared as an identity key.

A shared `request_id` or `trace_id` does **not** prove identity: one request produces many log lines. Such events are *linked* (same request, Observed) but kept separate, and the UI says "N events across M sources share request_id X".

## 8. Incidents (source-agnostic)

- **Detectors:** Python tracebacks (`Traceback (most recent call last):`, frames `File "…", line N, in f`, chained `During handling…` / `The above exception…`), psycopg/SQLAlchemy/Django DB errors (SQLSTATE codes, `OperationalError`, connection refused/reset/closed unexpectedly), Postgres server errors (`canceling statement due to statement timeout`, deadlocks), Celery (`Task …[uuid] raised unexpected`, `SoftTimeLimitExceeded`, `TimeLimitExceeded`, retries), and generic timeouts.
- **Fingerprint:** `hash(exception_type ‖ normalized top-N frames (module + function, no line numbers by default) ‖ message template)`. The message template replaces numbers, UUIDs, hex, quoted strings, emails and IPs with placeholders.
- **Grouping:** an identical fingerprint gives the same incident (Observed). Optional fuzzy merging (template edit distance with the same exception type) is Inferred and shown as "possibly related".
- **Incident record:** id, fingerprint, signature, first/last seen, count, affected sources, severity (max level seen), one representative event ref, and a reservoir of 50 sample event refs. Counts are exact up to the incident cap (default 100k incidents). Beyond the cap, new fingerprints go into an "other" bucket with a count-min sketch, flagged.
- **Multi-line joining:** per format, continuation lines (leading whitespace, `Traceback`, `Caused by`, `During handling`, `^\s+File "`) are joined up to 2,000 lines or 256 KB. In tail mode an idle flush timeout (default 2 s) applies. Truncation is flagged.
