//! The generator refuses to write anywhere except a local database whose name
//! starts with `strata_fixture`. This protects against pointing it at a real
//! database by mistake.

use std::fmt;

pub const REQUIRED_DB_PREFIX: &str = "strata_fixture";
/// Accepted too, for fixture databases created before the rename from StrataDB.
pub const LEGACY_DB_PREFIX: &str = "stratadb_fixture";
const LOCAL_HOSTS: [&str; 4] = ["localhost", "127.0.0.1", "::1", "[::1]"];

#[derive(Debug, PartialEq, Eq)]
pub struct UnsafeTarget(pub String);

impl fmt::Display for UnsafeTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "refusing to write: {}", self.0)
    }
}

impl std::error::Error for UnsafeTarget {}

/// Validate host and database name.
pub fn check_target(host: &str, dbname: &str) -> Result<(), UnsafeTarget> {
    if !LOCAL_HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
        return Err(UnsafeTarget(format!(
            "host '{host}' is not local (allowed: localhost, 127.0.0.1, ::1)"
        )));
    }
    if !dbname.starts_with(REQUIRED_DB_PREFIX) && !dbname.starts_with(LEGACY_DB_PREFIX) {
        return Err(UnsafeTarget(format!(
            "database '{dbname}' does not start with '{REQUIRED_DB_PREFIX}'"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_fixture_databases() {
        assert!(check_target("localhost", "strata_fixture").is_ok());
        assert!(check_target("127.0.0.1", "strata_fixture_s").is_ok());
        assert!(check_target("::1", "strata_fixture").is_ok());
        assert!(check_target("LOCALHOST", "strata_fixture").is_ok());
        assert!(check_target("db.prod.internal", "strata_fixture").is_err());
        assert!(check_target("10.0.0.5", "strata_fixture").is_err());
        assert!(check_target("localhost", "app").is_err());
        assert!(check_target("localhost", "my_strata_fixture").is_err());
        assert!(check_target("localhost.evil.com", "strata_fixture").is_err());
    }
}
