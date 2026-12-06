//! Error fingerprinting and grouping (docs/evidence-sources.md §8).
//!
//! * An identical fingerprint is the same incident (OBSERVED: same normalized signature).
//! * Patterns cluster non-error messages by template (numbers, ids, quoted strings removed).
//! * Everything is bounded: incident and pattern tables have caps with overflow counters.
#![forbid(unsafe_code)]

pub mod analyze;
pub mod fingerprint;
pub mod template;
pub mod view;

pub use analyze::{Analysis, Analyzer, Assignment, Bucket, Facet, Incident, Pattern};
pub use fingerprint::{Category, Signature, classify};
pub use template::template;
pub use view::{EventDetail, EventView, Page, PageFilter, ResultSet};

/// Stable 64-bit FNV-1a hash (in-memory identifiers, stable across runs and platforms).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
