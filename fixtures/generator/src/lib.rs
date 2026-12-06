//! Synthetic "messy" database generator with a ground-truth file.
//!
//! Generation is pure and deterministic (seeded ChaCha8): rows are produced as
//! PostgreSQL COPY text lines into a [`generate::TableStream`]. The binary streams them
//! into a local fixture database; tests use an in-memory sink.
#![forbid(unsafe_code)]

pub mod copy;
pub mod generate;
pub mod logs;
pub mod safety;
pub mod timeutil;
pub mod truth;
