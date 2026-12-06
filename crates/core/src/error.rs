use thiserror::Error;

/// Errors raised by core type constructors.
#[derive(Debug, Error, PartialEq)]
pub enum CoreError {
    #[error("confidence must be a finite number in [0, 1], got {0}")]
    InvalidConfidence(f64),
    #[error("a claim must carry at least one piece of evidence")]
    NoEvidence,
    #[error("an observed claim cannot rest only on absence of evidence")]
    ObservedFromAbsence,
    #[error("statement template contains a causal word ({0}); StrataDB never states causes")]
    CausalLanguage(&'static str),
}
