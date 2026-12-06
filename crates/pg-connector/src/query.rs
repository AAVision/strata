use std::borrow::Cow;

use crate::guard::{self, GuardError};

/// A bind parameter value.
#[derive(Debug, Clone, PartialEq)]
pub enum Bind {
    Text(String),
    I64(i64),
    I32(i32),
    F64(f64),
    Bool(bool),
    TextArray(Vec<String>),
}

impl From<&str> for Bind {
    fn from(v: &str) -> Self {
        Bind::Text(v.to_owned())
    }
}
impl From<String> for Bind {
    fn from(v: String) -> Self {
        Bind::Text(v)
    }
}
impl From<i64> for Bind {
    fn from(v: i64) -> Self {
        Bind::I64(v)
    }
}
impl From<i32> for Bind {
    fn from(v: i32) -> Self {
        Bind::I32(v)
    }
}
impl From<f64> for Bind {
    fn from(v: f64) -> Self {
        Bind::F64(v)
    }
}
impl From<bool> for Bind {
    fn from(v: bool) -> Self {
        Bind::Bool(v)
    }
}
impl From<Vec<String>> for Bind {
    fn from(v: Vec<String>) -> Self {
        Bind::TextArray(v)
    }
}

/// A statement that has passed the SQL guard. The only way to run SQL against
/// the target database is through this type, and the only way to build one is
/// [`GuardedQuery::new`], which runs [`guard::check`].
#[derive(Debug, Clone)]
pub struct GuardedQuery {
    id: &'static str,
    sql: Cow<'static, str>,
    binds: Vec<Bind>,
}

impl GuardedQuery {
    /// `id` is a stable name used in logs and as evidence (`Evidence::CatalogFact.query_id`).
    pub fn new(id: &'static str, sql: impl Into<Cow<'static, str>>) -> Result<Self, GuardError> {
        let sql = sql.into();
        guard::check(&sql)?;
        Ok(Self {
            id,
            sql,
            binds: Vec::new(),
        })
    }

    pub fn bind(mut self, value: impl Into<Bind>) -> Self {
        self.binds.push(value.into());
        self
    }

    pub fn id(&self) -> &'static str {
        self.id
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn binds(&self) -> &[Bind] {
        &self.binds
    }

    /// The same statement wrapped in `EXPLAIN (FORMAT JSON)`; re-checked by the guard.
    pub fn explain(&self) -> Result<GuardedQuery, GuardError> {
        let sql = format!(
            "EXPLAIN (FORMAT JSON) {}",
            self.sql.trim_end().trim_end_matches(';')
        );
        let mut q = GuardedQuery::new(self.id, sql)?;
        q.binds = self.binds.clone();
        Ok(q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_runs_the_guard() {
        assert!(GuardedQuery::new("x", "DELETE FROM t").is_err());
        let q = GuardedQuery::new("x", "SELECT $1::int")
            .expect("ok")
            .bind(5i32);
        assert_eq!(q.binds(), &[Bind::I32(5)]);
    }

    #[test]
    fn explain_wrapper_passes_guard_and_keeps_binds() {
        let q = GuardedQuery::new("x", "SELECT * FROM t WHERE a = $1;")
            .expect("ok")
            .bind("v");
        let e = q.explain().expect("explain ok");
        assert!(e.sql().starts_with("EXPLAIN (FORMAT JSON) SELECT"));
        assert!(!e.sql().ends_with(';'));
        assert_eq!(e.binds().len(), 1);
    }
}
