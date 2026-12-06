use serde::{Deserialize, Serialize};

/// Normalized severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "trace" => Level::Trace,
            "debug" | "dbg" => Level::Debug,
            "info" | "information" | "notice" | "informational" => Level::Info,
            "warn" | "warning" => Level::Warn,
            "error" | "err" | "exception" => Level::Error,
            "fatal" | "critical" | "crit" | "alert" | "emergency" | "emerg" | "panic" => {
                Level::Fatal
            }
            _ => return None,
        })
    }

    pub fn is_error(self) -> bool {
        self >= Level::Error
    }
}

/// Where an event's timestamp came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TsProvenance {
    /// The source's own event timestamp (e.g. CloudWatch `timestamp`).
    SourceTimestamp,
    /// A field inside the message.
    Field {
        name: String,
    },
    IngestionTime,
    /// A timestamp at the start of a plain-text line.
    LinePrefix,
    /// No timestamp of its own: inherited from the previous event in the same file
    /// (typically a continuation line).
    Inherited,
}

/// Pointer to the original event. Never a stored copy of sensitive text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawRef {
    CloudWatch {
        region: String,
        group: String,
        stream: String,
        event_id: String,
        ts_ms: i64,
    },
    File {
        path: String,
        byte_offset: u64,
        byte_len: u32,
    },
    Loki {
        endpoint: String,
        labels_hash: u64,
        ts_ns: String,
        line_hash: u64,
    },
    Otlp {
        origin: String,
        resource_idx: u32,
        scope_idx: u32,
        record_idx: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum IdKind {
    Request,
    Trace,
    Span,
    Task,
    /// A business entity id, e.g. `order_id`.
    Entity(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdProvenance {
    /// A structured field with a recognised name.
    Field,
    /// A pattern in the text (e.g. `RequestId: …`, `traceparent`).
    Pattern,
}

/// An identifier extracted from an event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExtractedId {
    pub kind: IdKind,
    pub value: String,
    /// Field name or pattern name that produced it.
    pub source: String,
    pub provenance: IdProvenance,
}

/// The normalized event. `message` is held in memory only; it is redacted
/// before display and never persisted by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceEvent {
    pub source_id: String,
    pub event_id: String,
    /// Unix milliseconds.
    pub timestamp_ms: i64,
    pub ts_provenance: TsProvenance,
    pub ingestion_ms: Option<i64>,
    pub level: Option<Level>,
    /// Display text (for JSON logs: the message field if present, otherwise the raw line).
    pub message: String,
    /// True if the message was cut at [`crate::MAX_MESSAGE_BYTES`].
    pub truncated: bool,
    /// Parsed JSON object, if the event was JSON (bounded).
    pub fields: Option<serde_json::Value>,
    /// Stream / file / label set the event came from.
    pub stream: String,
    pub group: String,
    pub raw_ref: RawRef,
    pub ids: Vec<ExtractedId>,
    /// Number of physical log events merged into this one (multi-line joining).
    pub joined: u32,
}
