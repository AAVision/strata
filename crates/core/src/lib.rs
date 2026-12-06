//! Core types shared by every Strata crate.
//!
//! The central idea: nothing the engine says is a bare fact. Every output is a
//! [`Claim`] tagged [`Status::Observed`] or [`Status::Inferred`], with a
//! [`Confidence`] and a non-empty list of [`Evidence`]. See `docs/evidence-model.md`.
#![forbid(unsafe_code)]

pub mod claim;
pub mod confidence;
pub mod env;
pub mod error;
pub mod limits;

pub use claim::{Claim, ClaimBuilder, ClaimId, ClaimKind, Evidence, Status, Subject};
pub use confidence::{Band, Confidence};
pub use error::CoreError;
pub use limits::LimitCode;
