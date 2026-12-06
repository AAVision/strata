//! Evidence sources: the normalized event model and everything that is
//! source-agnostic about logs (parsing, ID extraction, redaction, multi-line
//! joining). Adapters (CloudWatch, files, Loki, OTel) live in their own crates.
//! See `docs/evidence-sources.md`.
#![forbid(unsafe_code)]

pub mod build;
pub mod contract;
pub mod ids;
pub mod model;
pub mod multiline;
pub mod parse;
pub mod redact;
pub mod source;

pub use model::{EvidenceEvent, ExtractedId, IdKind, IdProvenance, Level, RawRef, TsProvenance};
pub use source::{
    Capabilities, CommonFilter, Completeness, CostEstimate, CostKind, EventBatch, EventSink,
    EvidenceSource, QueryOutcome, QueryRequest, QueryStats, SourceError, TimeRange,
};

/// Hard cap on a single message kept in memory (longer messages are truncated and flagged).
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
