use serde::{Deserialize, Serialize};

/// Stable caveat codes. Each maps to an entry in `docs/limits.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LimitCode {
    AbsenceNotProof,
    LogsOnlyWhatWasLogged,
    NoCauses,
    Sampled,
    StatsStale,
    SnapshotDrift,
    AxisNotTime,
    Uuidv7GeneratorTime,
    XminLastWriter,
    XminHorizonOld,
    XminBulk,
    NoCommitTs,
    FkUnindexedNotChecked,
    ClockSkew,
    WeakId,
    RedactionBestEffort,
    SourceGap,
    Truncated,
    MockOnly,
}
