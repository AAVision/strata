//! Environment variables. The project was renamed from StrataDB to Strata;
//! `STRATA_<NAME>` wins, `STRATADB_<NAME>` is still read as a fallback.

/// `STRATA_<suffix>`, else the legacy `STRATADB_<suffix>`.
pub fn var(suffix: &str) -> Option<String> {
    std::env::var(format!("STRATA_{suffix}"))
        .ok()
        .or_else(|| std::env::var(format!("STRATADB_{suffix}")).ok())
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_is_none() {
        assert_eq!(super::var("SURELY_NOT_SET_7f3a"), None);
    }
}
