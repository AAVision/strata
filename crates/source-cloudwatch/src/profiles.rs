//! List AWS profile names from ~/.aws/config and ~/.aws/credentials.
//! Only section headers are read; keys and secrets are never parsed or kept.

use std::collections::BTreeSet;
use std::path::PathBuf;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("AWS_CONFIG_FILE")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".aws").join("config")))
}

fn credentials_path() -> Option<PathBuf> {
    std::env::var_os("AWS_SHARED_CREDENTIALS_FILE")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".aws").join("credentials")))
}

/// Section names that are profiles. In `config`, profiles are `[profile x]` or `[default]`;
/// in `credentials`, every section is a profile.
pub fn parse_profile_headers(text: &str, is_config_file: bool) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let Some(inner) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) else {
            continue;
        };
        let inner = inner.trim();
        let name = if is_config_file {
            if inner == "default" {
                Some("default")
            } else {
                inner.strip_prefix("profile ").map(str::trim)
            }
        } else {
            Some(inner)
        };
        if let Some(n) = name.filter(|n| !n.is_empty() && n.len() <= 128) {
            out.push(n.to_owned());
        }
    }
    out
}

/// All profile names found locally (sorted, deduplicated). Missing files are fine.
pub fn list_profiles() -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Some(p) = config_path() {
        if let Ok(t) = std::fs::read_to_string(p) {
            set.extend(parse_profile_headers(&t, true));
        }
    }
    if let Some(p) = credentials_path() {
        if let Ok(t) = std::fs::read_to_string(p) {
            set.extend(parse_profile_headers(&t, false));
        }
    }
    set.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headers_only() {
        let cfg = "[default]\nregion = eu-west-1\n[profile prod-ro]\nsso_session = corp\n[sso-session corp]\nsso_start_url = https://x\n";
        assert_eq!(parse_profile_headers(cfg, true), vec!["default", "prod-ro"]);
        let creds = "[default]\naws_access_key_id = AKIA...\n[legacy]\naws_secret_access_key = x\n";
        assert_eq!(
            parse_profile_headers(creds, false),
            vec!["default", "legacy"]
        );
    }
}
