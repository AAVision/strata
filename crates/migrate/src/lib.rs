//! Field migration helper (emails first).
//!
//! 1. [`discover`]: find every place emails are stored: columns named like
//!    emails, text columns whose sampled values look like addresses, and keys
//!    inside JSON columns.
//! 2. [`profile`]: exact read-only counts per place: clean, fixable (and why),
//!    or needing a person; with on-screen samples.
//! 3. [`plan`]: consolidate into one target column. Every number in the plan
//!    comes from a read-only `SELECT` built from the same SQL the migration
//!    uses, and the generated script refuses to commit if the data no longer
//!    matches those numbers.
//!
//! Strata never writes to the database: the plan is SQL for the user to
//! review, dry-run and run. Generated files hold no row values.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

pub mod discover;
pub mod email;
pub mod generic;
pub mod plan;
pub mod profile;
pub mod report;
pub mod rules;
pub mod selfcheck;
pub mod spider;

pub use email::{Category, LowerMode};

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error(transparent)]
    Connector(#[from] strata_pg_connector::ConnectorError),
    #[error("SQL guard rejected a generated query ({0}); this is a bug in Strata")]
    Guard(String),
    #[error("{0}")]
    Invalid(String),
    #[error("cancelled")]
    Cancelled,
}

impl From<strata_pg_connector::guard::GuardError> for MigrateError {
    fn from(e: strata_pg_connector::guard::GuardError) -> Self {
        MigrateError::Guard(e.to_string())
    }
}

/// A quoted SQL identifier.
pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// One place where values are stored: a column, or a key path inside a JSON column.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    pub schema: String,
    pub table: String,
    pub column: String,
    /// Object keys inside a json/jsonb column; empty for a plain column.
    #[serde(default)]
    pub json_path: Vec<String>,
    pub data_type: String,
}

impl Location {
    /// `schema.table.column` or `schema.table.column#a.b`.
    pub fn id(&self) -> String {
        let base = format!("{}.{}.{}", self.schema, self.table, self.column);
        if self.json_path.is_empty() {
            base
        } else {
            format!("{base}#{}", self.json_path.join("."))
        }
    }

    pub fn is_json(&self) -> bool {
        !self.json_path.is_empty()
    }

    pub fn table_sql(&self) -> String {
        format!("{}.{}", ident(&self.schema), ident(&self.table))
    }

    pub fn same_table(&self, o: &Location) -> bool {
        self.schema == o.schema && self.table == o.table
    }

    /// The value as an expression on table alias `alias`.
    pub fn expr(&self, alias: &str) -> String {
        let col = format!("{alias}.{}", ident(&self.column));
        if self.json_path.is_empty() {
            col
        } else {
            let keys: Vec<String> = self.json_path.iter().map(|k| email::lit(k)).collect();
            format!("({col} #>> ARRAY[{}]::text[])", keys.join(", "))
        }
    }
}

/// Text-like column types that can hold an address.
pub fn is_text_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    if t.ends_with("[]") {
        return false;
    }
    t == "text"
        || t == "citext"
        || t.starts_with("character varying")
        || t.starts_with("varchar")
        || t.starts_with("character")
}

pub fn is_json_type(t: &str) -> bool {
    matches!(t.to_ascii_lowercase().as_str(), "json" | "jsonb")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_expressions() {
        let mut l = Location {
            schema: "public".into(),
            table: "orders".into(),
            column: "payload".into(),
            json_path: vec!["customer".into(), "e'mail".into()],
            data_type: "jsonb".into(),
        };
        assert_eq!(l.id(), "public.orders.payload#customer.e'mail");
        assert_eq!(
            l.expr("s"),
            "(s.\"payload\" #>> ARRAY['customer', 'e''mail']::text[])"
        );
        l.json_path.clear();
        assert_eq!(l.expr("s"), "s.\"payload\"");
    }

    #[test]
    fn text_types() {
        assert!(is_text_type("character varying(255)"));
        assert!(is_text_type("citext"));
        assert!(is_text_type("character(40)"));
        assert!(!is_text_type("character varying[]"));
        assert!(!is_text_type("boolean"));
        assert!(is_json_type("jsonb"));
    }
}
