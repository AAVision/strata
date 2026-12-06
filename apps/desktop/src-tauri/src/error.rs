use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

/// Error returned to the UI as `{ kind, message }`. Messages never contain secrets.
#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    #[error(transparent)]
    Connector(#[from] stratadb_pg_connector::ConnectorError),
    #[error(transparent)]
    Store(#[from] stratadb_store::StoreError),
    #[error(transparent)]
    Profiler(#[from] stratadb_profiler::ProfilerError),
    #[error("internal error: {0}")]
    Internal(String),
}

impl CmdError {
    fn kind(&self) -> &'static str {
        use stratadb_pg_connector::ConnectorError as C;
        match self {
            CmdError::Invalid(_) => "invalid",
            CmdError::NotFound(_) => "not_found",
            CmdError::Connector(C::Guard(_)) => "guard",
            CmdError::Connector(C::Config(_)) => "invalid",
            CmdError::Connector(C::NotReadOnly { .. } | C::WriteRejectedByServer(_)) => "safety",
            CmdError::Connector(C::CostGuard { .. }) => "cost_guard",
            CmdError::Connector(C::Timeout | C::LockTimeout) => "timeout",
            CmdError::Connector(_) => "database",
            CmdError::Store(_) => "store",
            CmdError::Profiler(_) => "database",
            CmdError::Internal(_) => "internal",
        }
    }
}

impl Serialize for CmdError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("CmdError", 2)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_kind_and_message() {
        let e = CmdError::Connector(stratadb_pg_connector::ConnectorError::Timeout);
        let v = serde_json::to_value(&e).expect("json");
        assert_eq!(v["kind"], "timeout");
        assert!(
            v["message"]
                .as_str()
                .expect("str")
                .contains("statement_timeout")
        );
    }
}
