//! Schema discovery and (from Phase 2) column signatures.
#![forbid(unsafe_code)]

pub mod schema;

pub use schema::{
    CatalogSnapshot, Column, DiscoverOptions, ForeignKey, Index, ProfilerError, Table, discover,
};
