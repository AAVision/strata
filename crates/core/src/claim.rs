use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Confidence, CoreError, LimitCode};

/// Whether a claim was read directly from data or concluded from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    /// Read directly from data: a value, a catalog entry, a setting.
    Observed,
    /// Statistical or heuristic conclusion.
    Inferred,
}

/// What a claim is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    Database {
        name: String,
    },
    Table {
        schema: String,
        table: String,
    },
    Column {
        schema: String,
        table: String,
        column: String,
    },
    Row {
        schema: String,
        table: String,
        pk: String,
    },
    Setting {
        name: String,
    },
    Role {
        name: String,
    },
}

/// The kinds of claims the engine can make. Each kind has a fixed statement
/// template: the engine never writes free-form prose, and never states causes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKind {
    /// A server or session setting has a given value.
    SettingValue,
    /// The connected role's privileges.
    RolePrivilege,
    /// The session is in read-only mode.
    SessionReadOnly,
    /// The server is a hot standby (replica).
    ServerRole,
    /// A table exists with an estimated row count.
    TableExists,
    /// A foreign key is declared.
    ForeignKeyDeclared,
    /// A foreign key column has no supporting index.
    ForeignKeyUnindexed,
    /// The ordering axis used for era detection.
    EraAxis,
    /// Column signatures change at an axis interval.
    EraBoundary,
    /// One window differs from neighbours that agree with each other.
    EraFossil,
    /// Boundaries in several tables fall within one time interval.
    CrossTableFault,
    /// A row's history as reconstructed from the database (Séance).
    RowBiographyEvent,
    /// A log or trace record references a database row.
    EvidenceLink,
}

impl ClaimKind {
    /// Fixed statement template. `{name}` placeholders are filled from params.
    pub fn template(self) -> &'static str {
        match self {
            ClaimKind::SettingValue => "Setting {name} is {value}",
            ClaimKind::RolePrivilege => "Role {role} {privilege}",
            ClaimKind::SessionReadOnly => "Session transaction_read_only is {value}",
            ClaimKind::ServerRole => "Server is a {role}",
            ClaimKind::TableExists => {
                "Table {table} exists with about {rows} rows (planner estimate)"
            }
            ClaimKind::ForeignKeyDeclared => "Foreign key {name} links {from} to {to}",
            ClaimKind::ForeignKeyUnindexed => {
                "Foreign key {name} on {from} has no index starting with its columns"
            }
            ClaimKind::EraAxis => "Eras of {table} are ordered by {axis} ({how})",
            ClaimKind::EraBoundary => {
                "Column signatures of {table} change between {lo} and {hi} in {columns}"
            }
            ClaimKind::EraFossil => {
                "Rows of {table} between {lo} and {hi} differ from neighbouring rows in {columns}"
            }
            ClaimKind::CrossTableFault => "Boundaries in {n} tables fall within [{lo}, {hi}]",
            ClaimKind::RowBiographyEvent => "{row}: {event} ({source})",
            ClaimKind::EvidenceLink => "{source} record {record} references {row} via {via}",
        }
    }

    pub const ALL: [ClaimKind; 13] = [
        ClaimKind::SettingValue,
        ClaimKind::RolePrivilege,
        ClaimKind::SessionReadOnly,
        ClaimKind::ServerRole,
        ClaimKind::TableExists,
        ClaimKind::ForeignKeyDeclared,
        ClaimKind::ForeignKeyUnindexed,
        ClaimKind::EraAxis,
        ClaimKind::EraBoundary,
        ClaimKind::EraFossil,
        ClaimKind::CrossTableFault,
        ClaimKind::RowBiographyEvent,
        ClaimKind::EvidenceLink,
    ];
}

/// A piece of evidence behind a claim. Holds identifiers and aggregates only,
/// never raw row values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Evidence {
    /// A fact read from the system catalog or a setting.
    CatalogFact {
        query_id: String,
        description: String,
    },
    /// An aggregate computed by a query.
    Aggregate {
        query_id: String,
        metric: String,
        value: f64,
    },
    /// A reference to a row by identifier.
    RowReference {
        schema: String,
        table: String,
        pk: String,
    },
    /// "Searched X, found nothing". Never proof of absence.
    Absence { what: String, searched: String },
}

impl Evidence {
    fn is_absence(&self) -> bool {
        matches!(self, Evidence::Absence { .. })
    }
}

/// Content-addressed claim identifier (BLAKE3 of kind, subject and evidence).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClaimId(String);

impl ClaimId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Rehydrate an id read from storage.
    pub fn from_stored(s: impl Into<String>) -> Self {
        Self(s.into())
    }
}

impl fmt::Display for ClaimId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A statement the engine makes, with its status, confidence and evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub id: ClaimId,
    pub kind: ClaimKind,
    pub subject: Subject,
    pub status: Status,
    pub confidence: Confidence,
    pub statement: String,
    pub evidence: Vec<Evidence>,
    pub caveats: Vec<LimitCode>,
    pub produced_by: String,
}

/// Builder that enforces the claim rules at construction time.
#[derive(Debug)]
pub struct ClaimBuilder {
    kind: ClaimKind,
    subject: Subject,
    status: Status,
    confidence: Confidence,
    params: BTreeMap<&'static str, String>,
    evidence: Vec<Evidence>,
    caveats: Vec<LimitCode>,
    produced_by: String,
}

/// Words that imply a cause. Templates must not contain them (docs/evidence-model.md §3).
pub const CAUSAL_WORDS: [&str; 4] = ["because", "caused by", "due to", "led to"];

fn causal_word_in(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    CAUSAL_WORDS.iter().copied().find(|w| lower.contains(w))
}

impl ClaimBuilder {
    /// An observed fact: confidence 1.0.
    pub fn observed(kind: ClaimKind, subject: Subject, produced_by: impl Into<String>) -> Self {
        Self::new(
            kind,
            subject,
            Status::Observed,
            Confidence::OBSERVED,
            produced_by,
        )
    }

    /// An inferred conclusion with a heuristic confidence.
    pub fn inferred(
        kind: ClaimKind,
        subject: Subject,
        confidence: Confidence,
        produced_by: impl Into<String>,
    ) -> Self {
        Self::new(kind, subject, Status::Inferred, confidence, produced_by)
    }

    fn new(
        kind: ClaimKind,
        subject: Subject,
        status: Status,
        confidence: Confidence,
        produced_by: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            subject,
            status,
            confidence,
            params: BTreeMap::new(),
            evidence: Vec::new(),
            caveats: Vec::new(),
            produced_by: produced_by.into(),
        }
    }

    pub fn param(mut self, key: &'static str, value: impl fmt::Display) -> Self {
        self.params.insert(key, value.to_string());
        self
    }

    pub fn evidence(mut self, e: Evidence) -> Self {
        self.evidence.push(e);
        self
    }

    pub fn caveat(mut self, c: LimitCode) -> Self {
        if !self.caveats.contains(&c) {
            self.caveats.push(c);
        }
        self
    }

    pub fn build(mut self) -> Result<Claim, CoreError> {
        if self.evidence.is_empty() {
            return Err(CoreError::NoEvidence);
        }
        if self.status == Status::Observed && self.evidence.iter().all(Evidence::is_absence) {
            return Err(CoreError::ObservedFromAbsence);
        }
        let template = self.kind.template();
        if let Some(w) = causal_word_in(template) {
            return Err(CoreError::CausalLanguage(w));
        }
        if self.evidence.iter().any(Evidence::is_absence) {
            self = self.caveat(LimitCode::AbsenceNotProof);
        }
        let statement = render(template, &self.params);
        let id = claim_id(self.kind, &self.subject, &self.evidence);
        Ok(Claim {
            id,
            kind: self.kind,
            subject: self.subject,
            status: self.status,
            confidence: self.confidence,
            statement,
            evidence: self.evidence,
            caveats: self.caveats,
            produced_by: self.produced_by,
        })
    }
}

fn render(template: &str, params: &BTreeMap<&'static str, String>) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match params.get(key) {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn claim_id(kind: ClaimKind, subject: &Subject, evidence: &[Evidence]) -> ClaimId {
    // serde_json output for these types is deterministic (no maps with random order).
    let mut hasher = blake3::Hasher::new();
    let payload = serde_json::json!({ "kind": kind, "subject": subject, "evidence": evidence });
    hasher.update(payload.to_string().as_bytes());
    let hex = hasher.finalize().to_hex();
    ClaimId(hex[..32].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Subject {
        Subject::Table {
            schema: "public".into(),
            table: "orders".into(),
        }
    }

    fn fact() -> Evidence {
        Evidence::CatalogFact {
            query_id: "q1".into(),
            description: "pg_class row".into(),
        }
    }

    #[test]
    fn claim_without_evidence_is_rejected() {
        let r = ClaimBuilder::observed(ClaimKind::TableExists, table(), "test").build();
        assert_eq!(r.expect_err("must be rejected"), CoreError::NoEvidence);
    }

    #[test]
    fn observed_claim_cannot_rest_on_absence_only() {
        let r = ClaimBuilder::observed(ClaimKind::TableExists, table(), "test")
            .evidence(Evidence::Absence {
                what: "x".into(),
                searched: "y".into(),
            })
            .build();
        assert_eq!(
            r.expect_err("must be rejected"),
            CoreError::ObservedFromAbsence
        );
    }

    #[test]
    fn absence_adds_caveat_on_inferred_claim() {
        let c = ClaimBuilder::inferred(
            ClaimKind::ForeignKeyUnindexed,
            table(),
            Confidence::clamped(0.6),
            "test",
        )
        .evidence(Evidence::Absence {
            what: "index".into(),
            searched: "pg_index".into(),
        })
        .build()
        .expect("valid");
        assert!(c.caveats.contains(&LimitCode::AbsenceNotProof));
    }

    #[test]
    fn statement_is_rendered_from_template() {
        let c = ClaimBuilder::observed(ClaimKind::TableExists, table(), "test")
            .param("table", "public.orders")
            .param("rows", 42)
            .evidence(fact())
            .build()
            .expect("valid");
        assert_eq!(
            c.statement,
            "Table public.orders exists with about 42 rows (planner estimate)"
        );
        assert_eq!(c.status, Status::Observed);
        assert_eq!(c.confidence.value(), 1.0);
    }

    #[test]
    fn missing_params_stay_visible() {
        assert_eq!(render("a {x} b {y", &BTreeMap::new()), "a {x} b {y");
    }

    #[test]
    fn ids_are_content_addressed() {
        let a = ClaimBuilder::observed(ClaimKind::TableExists, table(), "t1")
            .param("rows", 1)
            .evidence(fact())
            .build()
            .expect("valid");
        let b = ClaimBuilder::observed(ClaimKind::TableExists, table(), "t2")
            .param("rows", 2)
            .evidence(fact())
            .build()
            .expect("valid");
        assert_eq!(
            a.id, b.id,
            "statement params and producer do not change identity"
        );
        let c = ClaimBuilder::observed(ClaimKind::TableExists, table(), "t1")
            .evidence(Evidence::CatalogFact {
                query_id: "q2".into(),
                description: "x".into(),
            })
            .build()
            .expect("valid");
        assert_ne!(a.id, c.id);
    }

    #[test]
    fn no_template_contains_causal_language() {
        for kind in ClaimKind::ALL {
            assert_eq!(causal_word_in(kind.template()), None, "{kind:?}");
        }
    }

    #[test]
    fn claim_roundtrips_through_json() {
        let c = ClaimBuilder::observed(ClaimKind::TableExists, table(), "t")
            .evidence(fact())
            .build()
            .expect("valid");
        let s = serde_json::to_string(&c).expect("ser");
        let back: Claim = serde_json::from_str(&s).expect("de");
        assert_eq!(c, back);
    }
}
