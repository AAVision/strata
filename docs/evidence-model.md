# Evidence and confidence model

Every user-visible output is a **Claim**. Nothing is displayed or exported as a bare fact.

## 1. Types (design, lives in `core`)

```rust
pub enum Status {
    Observed,  // read directly from data: a value, a catalog entry, a log line containing an ID
    Inferred,  // statistical or heuristic conclusion
}

pub struct Claim {
    pub id: ClaimId,                 // stable hash of (kind, subject, evidence keys)
    pub kind: ClaimKind,             // e.g. EraBoundary, AxisChoice, OrphanRow, TransactionMate, EventLink …
    pub subject: Subject,            // Table | Column | Row{table, pk} | Era | Boundary | Fault | Incident | Event
    pub status: Status,
    pub confidence: Confidence,      // for Observed claims: 1.0 for "this value was read"
    pub statement: String,           // human sentence, generated from a template, never free-form invention
    pub evidence: Vec<Evidence>,     // non-empty, always
    pub caveats: Vec<LimitRef>,      // links into limits.md entries (e.g. XMIN_FROZEN, SAMPLED)
    pub produced_by: Producer,       // method name + version + parameters hash
}

pub enum Evidence {
    CatalogFact   { query_id: QueryId, description: String },    // pg_constraint row, pg_stats entry
    Aggregate     { query_id: QueryId, metric: Metric, value: f64, sample: SampleInfo },
    TestResult    { test: TestKind, statistic: f64, p_value: Option<f64>, effect_size: f64, n_before: u64, n_after: u64 },
    RowReference  { table: TableRef, pk: PkValue },               // identifiers only
    EventReference{ source_id: SourceId, event_id: EventId, raw_ref: RawRef },
    IdMatch       { id_kind: IdKind, value_hash: Hash, rule_id: RuleId, field: String },
    TimeProximity { delta: Duration, skew_tolerance: Duration, local_event_density: f64 },
    Absence       { what: String, searched: SearchScope },        // "searched X, found nothing" (never proof)
}

pub struct SampleInfo { pub method: SampleMethod, pub rows_examined: u64, pub rows_estimated_total: u64, pub bias_note: LimitRef }
```

## 2. Confidence: what the number means

A confidence is a score in **[0, 1]** plus a **band** (`High ≥ 0.8`, `Medium 0.5–0.8`, `Low < 0.5`). The UI shows the band first, with solid lines for High and dashed lines for Medium and Low. The score is available on hover and in exports.

**Honesty rule:** a confidence is a calibrated heuristic, not a probability, unless the doc for that `ClaimKind` says it has been calibrated against fixtures. Phase 2 publishes reliability curves (predicted band vs. actual hit rate on ground truth) for era boundaries. Until a kind is calibrated, its tooltip says "heuristic score".

How each family computes confidence:

| Claim family | Status | Confidence basis |
|---|---|---|
| Row value, FK constraint exists, row has no parent | Observed | 1.0, with the query that showed it as evidence |
| Axis choice | Observed (what we used) + Inferred (why it's time-like) | Name/type/default/`pg_stats.correlation` evidence, combined by a fixed rule table |
| Era boundary | Inferred | f(effect size, persistence windows, sample size, FDR-adjusted p-value), see `eras-design.md` |
| "Value X is new after boundary" | Inferred | 1 − (1 − p)^n: the chance we would have seen X before if it had existed at its post-boundary rate p, given n sampled rows before |
| Cross-table fault | Inferred | Number of tables, interval tightness, and a Poisson null model of chance coincidence |
| Transaction mate (same xmin) | Inferred | Reduced by xmin reliability class, bulk-load suspicion, and wraparound risk |
| Partial-write suspicion | Inferred | Peer completion rate and peer sample size (Wilson lower bound) |
| Event↔row link by identical ID | Observed | 1.0 for "the value matches". A separate caveat covers ID collision risk for low-entropy IDs (small integers) |
| Event↔row link by time | Inferred | Decays with Δt, is penalised by event density, and is capped at 0.6 |
| Incident grouping, exact fingerprint | Observed | Identical normalized signature |
| Incident grouping, fuzzy | Inferred | Template similarity |

## 3. Rules the engine enforces

1. A Claim with an empty `evidence` list cannot be constructed. The constructor returns `Err`, and a unit test covers this.
2. `statement` strings come from a fixed template per `ClaimKind`. The engine never generates causal narratives. The words "because", "caused by" and "due to" are banned in templates, and a test greps the template table for them.
3. An `Absence` evidence item can never raise confidence in an Observed claim. It can only appear in Inferred claims, and it always carries the `ABSENCE_NOT_PROOF` caveat.
4. Sampled evidence always carries `SAMPLED` with its bias note.
5. Claims are content-addressed. Re-running the same method with the same parameters on unchanged data reproduces the same `ClaimId`, which makes caching and diffing between scans possible.

## 4. Timeline (Séance)

The timeline is an ordered list of `(time_or_order_position, ClaimId)`. Its position has its own provenance: `AxisValue` (the row's timestamp column), `CommitTimestamp` (Observed, only if `track_commit_timestamp` was on), `EventTimestamp` (from a log source, carrying that source's clock-skew caveat) or `OrderOnly` (relative ordering without a time). The UI never shows a precise time for an `OrderOnly` position.
