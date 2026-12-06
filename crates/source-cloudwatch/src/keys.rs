//! Pasted AWS access keys. Accepts what people actually copy:
//!
//! ```text
//! export AWS_ACCESS_KEY_ID="AKIA..."          (bash/zsh, with or without quotes)
//! AWS_SECRET_ACCESS_KEY=...                   (plain env)
//! set AWS_SESSION_TOKEN=...                   (Windows cmd)
//! $Env:AWS_ACCESS_KEY_ID="..."                (PowerShell)
//! aws_access_key_id = ...                     (~/.aws/credentials section)
//! ```
//!
//! The secret and session token are wrapped in `SecretString` immediately;
//! `Debug` never prints them, and previews only show a masked key id.

use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct AwsKeys {
    pub access_key_id: String,
    pub secret_access_key: SecretString,
    pub session_token: Option<SecretString>,
}

/// Safe-to-display summary of pasted keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeysPreview {
    /// e.g. `AKIA…WXYZ`
    pub access_key_id_masked: String,
    pub has_session_token: bool,
    /// ASIA… keys are temporary (STS) and expire.
    pub temporary: bool,
    /// AWS_REGION / AWS_DEFAULT_REGION if present in the paste.
    pub region_hint: Option<String>,
    pub warnings: Vec<String>,
}

const NAMES: [&str; 6] = [
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_DEFAULT_REGION",
    "AWS_REGION",
];

/// Value after `NAME`: skips spaces, then `=` (or, for `setx NAME "v"`, a quote),
/// then a quoted string or a bare token ending at whitespace, `;`, `&` or a quote.
fn value_after(rest: &str) -> Option<&str> {
    let r = rest.trim_start_matches([' ', '\t']);
    let r = match r.strip_prefix('=') {
        Some(after) => after.trim_start_matches([' ', '\t']),
        None if r.starts_with(['"', '\'']) && r.len() < rest.len() => r,
        None => return None,
    };
    if let Some(q) = r.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let body = &r[1..];
        return Some(body.find(q).map_or(body, |end| &body[..end]));
    }
    let end = r
        .find(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '"' | '\''))
        .unwrap_or(r.len());
    Some(&r[..end])
}

/// Parse a pasted block. Returns the keys plus an optional region hint.
///
/// Pairs are found anywhere in the text, so it copes with `export`, `set`, `$Env:`, `setx`,
/// credentials-file lines (`aws_access_key_id = …`), `;`/`&&` chains, and pastes whose line
/// breaks were lost. Lines starting with `#` are ignored; for repeated names the last wins.
pub fn parse(text: &str) -> Result<(AwsKeys, Option<String>), String> {
    let mut id = None;
    let mut secret = None;
    let mut token = None;
    let mut region = None;
    let cleaned: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    // ASCII upper-casing keeps byte offsets identical, so positions map back to `cleaned`.
    let upper = cleaned.to_ascii_uppercase();
    let mut found: Vec<(usize, &str)> = Vec::new();
    for name in NAMES {
        let mut from = 0;
        while let Some(off) = upper[from..].find(name) {
            let at = from + off;
            from = at + name.len();
            let before_ok = upper[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            let after = upper[from..].chars().next();
            let after_ok = after.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            if before_ok && after_ok {
                found.push((at, name));
            }
        }
    }
    found.sort_unstable_by_key(|(at, _)| *at);
    for (at, name) in found {
        let Some(val) = value_after(&cleaned[at + name.len()..]) else {
            continue;
        };
        if val.is_empty() {
            continue;
        }
        let val = val.to_owned();
        match name {
            "AWS_ACCESS_KEY_ID" => id = Some(val),
            "AWS_SECRET_ACCESS_KEY" => secret = Some(SecretString::from(val)),
            "AWS_SESSION_TOKEN" | "AWS_SECURITY_TOKEN" => token = Some(SecretString::from(val)),
            _ => region = Some(val),
        }
    }
    let id = id.ok_or("AWS_ACCESS_KEY_ID not found in the pasted text")?;
    let secret = secret.ok_or("AWS_SECRET_ACCESS_KEY not found in the pasted text")?;
    let id_ok = id.len() == 20
        && (id.starts_with("AKIA") || id.starts_with("ASIA"))
        && id
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if !id_ok {
        return Err("AWS_ACCESS_KEY_ID should be 20 characters starting with AKIA or ASIA".into());
    }
    let s = secret.expose_secret();
    if s.len() < 30 || s.chars().any(char::is_whitespace) {
        return Err(
            "AWS_SECRET_ACCESS_KEY looks incomplete (expected ~40 characters, no spaces)".into(),
        );
    }
    if id.starts_with("ASIA") && token.is_none() {
        return Err("ASIA… keys are temporary and need AWS_SESSION_TOKEN as well".into());
    }
    Ok((
        AwsKeys {
            access_key_id: id,
            secret_access_key: secret,
            session_token: token,
        },
        region,
    ))
}

pub fn preview(keys: &AwsKeys, region_hint: Option<String>) -> KeysPreview {
    let id = &keys.access_key_id;
    let masked = format!("{}…{}", &id[..4], &id[id.len() - 4..]);
    let temporary = id.starts_with("ASIA");
    let mut warnings = Vec::new();
    if temporary {
        warnings.push(
            "Temporary credentials expire (often after 1–12 hours); paste new ones when they do."
                .into(),
        );
    } else {
        warnings.push(
            "Long-lived IAM user keys: prefer a dedicated read-only IAM user (TESTING.md §5.1), or SSO profiles.".into(),
        );
    }
    KeysPreview {
        access_key_id_masked: masked,
        has_session_token: keys.session_token.is_some(),
        temporary,
        region_hint,
        warnings,
    }
}

/// Serialize for the OS keychain (one entry per source).
pub fn to_keychain_json(k: &AwsKeys) -> String {
    serde_json::json!({
        "id": k.access_key_id,
        "secret": k.secret_access_key.expose_secret(),
        "token": k.session_token.as_ref().map(|t| t.expose_secret().to_owned()),
    })
    .to_string()
}

pub fn from_keychain_json(s: &str) -> Option<AwsKeys> {
    let v: serde_json::Value = serde_json::from_str(s).ok()?;
    Some(AwsKeys {
        access_key_id: v.get("id")?.as_str()?.to_owned(),
        secret_access_key: SecretString::from(v.get("secret")?.as_str()?.to_owned()),
        session_token: v
            .get("token")
            .and_then(|t| t.as_str())
            .map(|t| SecretString::from(t.to_owned())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "AKIAIOSFODNN7EXAMPLE";
    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

    #[test]
    fn bash_exports_with_quotes() {
        let t = format!(
            "export AWS_ACCESS_KEY_ID=\"{ID}\"\nexport AWS_SECRET_ACCESS_KEY=\"{SECRET}\"\nexport AWS_SESSION_TOKEN=\"\"\n"
        );
        let (k, r) = parse(&t).expect("parse");
        assert_eq!(k.access_key_id, ID);
        assert_eq!(k.secret_access_key.expose_secret(), SECRET);
        assert!(k.session_token.is_none(), "empty token is ignored");
        assert!(r.is_none());
    }

    #[test]
    fn other_shells_and_credentials_file() {
        for t in [
            format!("AWS_ACCESS_KEY_ID={ID}\nAWS_SECRET_ACCESS_KEY={SECRET}"),
            format!("set AWS_ACCESS_KEY_ID={ID}\r\nset AWS_SECRET_ACCESS_KEY={SECRET}\r\n"),
            format!("$Env:AWS_ACCESS_KEY_ID=\"{ID}\"\n$Env:AWS_SECRET_ACCESS_KEY=\"{SECRET}\""),
            format!("[default]\naws_access_key_id = {ID}\naws_secret_access_key = {SECRET}\n"),
            format!("export AWS_ACCESS_KEY_ID='{ID}'; export AWS_SECRET_ACCESS_KEY='{SECRET}';"),
        ] {
            let t = t.replace("; export", "\nexport");
            let (k, _) = parse(&t).unwrap_or_else(|e| panic!("{e}: {t}"));
            assert_eq!(k.access_key_id, ID);
        }
    }

    #[test]
    fn temporary_keys_need_a_token_and_region_is_picked_up() {
        let tmp_id = "ASIAIOSFODNN7EXAMPLE";
        let bad =
            format!("export AWS_ACCESS_KEY_ID={tmp_id}\nexport AWS_SECRET_ACCESS_KEY={SECRET}");
        assert!(parse(&bad).is_err());
        let good = format!(
            "{bad}\nexport AWS_SESSION_TOKEN=IQoJb3JpZ2luX2VjEXAMPLE\nexport AWS_DEFAULT_REGION=eu-west-1"
        );
        let (k, r) = parse(&good).expect("parse");
        assert!(k.session_token.is_some());
        assert_eq!(r.as_deref(), Some("eu-west-1"));
        let p = preview(&k, r);
        assert!(p.temporary && p.has_session_token);
        assert_eq!(p.access_key_id_masked, "ASIA…MPLE");
    }

    #[test]
    fn pastes_with_lost_line_breaks_and_chains() {
        for t in [
            format!(
                "export AWS_ACCESS_KEY_ID=\"{ID}\"export AWS_SECRET_ACCESS_KEY=\"{SECRET}\"export AWS_REGION=\"us-east-1\""
            ),
            format!(
                "export AWS_ACCESS_KEY_ID={ID}; export AWS_SECRET_ACCESS_KEY={SECRET} && export AWS_REGION=us-east-1"
            ),
            format!(
                "setx AWS_ACCESS_KEY_ID \"{ID}\"\nsetx AWS_SECRET_ACCESS_KEY \"{SECRET}\"\nAWS_REGION=us-east-1"
            ),
            format!(
                "# export AWS_ACCESS_KEY_ID=AKIAOLDOLDOLDOLDOLDO\nAWS_ACCESS_KEY_ID={ID}  # current\nAWS_SECRET_ACCESS_KEY={SECRET}\nAWS_DEFAULT_REGION=us-east-1"
            ),
        ] {
            let (k, region) = parse(&t).unwrap_or_else(|e| panic!("{e}: {t}"));
            assert_eq!(k.access_key_id, ID, "{t}");
            assert_eq!(k.secret_access_key.expose_secret(), SECRET, "{t}");
            assert_eq!(region.as_deref(), Some("us-east-1"), "{t}");
        }
        // A name that is only a prefix of another variable is not a match.
        assert!(
            parse(&format!(
                "MY_AWS_ACCESS_KEY_ID={ID}\nAWS_SECRET_ACCESS_KEY={SECRET}"
            ))
            .is_err()
        );
    }

    #[test]
    fn rejects_garbage_and_never_debug_prints_secrets() {
        assert!(parse("hello").is_err());
        assert!(
            parse(&format!(
                "AWS_ACCESS_KEY_ID=nope\nAWS_SECRET_ACCESS_KEY={SECRET}"
            ))
            .is_err()
        );
        assert!(
            parse(&format!(
                "AWS_ACCESS_KEY_ID={ID}\nAWS_SECRET_ACCESS_KEY=short"
            ))
            .is_err()
        );
        let (k, _) = parse(&format!(
            "AWS_ACCESS_KEY_ID={ID}\nAWS_SECRET_ACCESS_KEY={SECRET}"
        ))
        .expect("parse");
        assert!(!format!("{k:?}").contains(SECRET));
        let back = from_keychain_json(&to_keychain_json(&k)).expect("roundtrip");
        assert_eq!(back.secret_access_key.expose_secret(), SECRET);
    }
}
