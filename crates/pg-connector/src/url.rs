//! Parse `postgres://` / `postgresql://` connection URLs.
//!
//! The password (if present) is split off into a [`SecretString`] immediately
//! and never kept in the URL or config. Query parameters are an allow-list:
//! in particular `options=` is rejected, because it could carry
//! `-c default_transaction_read_only=off` and undo a safety layer.

use secrecy::SecretString;
use serde::Serialize;
use url::Url;

use crate::ConnectorError;
use crate::config::{ConnectionConfig, SslMode};

/// Query parameters we understand. Anything else is an error, never silently ignored.
const ALLOWED_PARAMS: &[&str] = &[
    "sslmode",
    "sslrootcert",
    "application_name",
    "connect_timeout",
];

/// A parsed URL: where to connect, plus the password if the URL carried one.
#[derive(Debug)]
pub struct ParsedUrl {
    pub config: ConnectionConfig,
    pub password: Option<SecretString>,
}

/// Safe-to-display summary of a URL (no password).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlPreview {
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub user: String,
    pub sslmode: String,
    pub has_password: bool,
    /// The URL with the password replaced by `***`.
    pub redacted: String,
}

fn decode(s: &str) -> Result<String, ConnectorError> {
    percent_decode(s)
        .ok_or_else(|| ConnectorError::Config("invalid percent-encoding in URL".into()))
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn parse_postgres_url(input: &str) -> Result<ParsedUrl, ConnectorError> {
    let input = input.trim();
    let url =
        Url::parse(input).map_err(|e| ConnectorError::Config(format!("not a valid URL: {e}")))?;
    match url.scheme() {
        "postgres" | "postgresql" => {}
        other => {
            return Err(ConnectorError::Config(format!(
                "URL scheme must be postgres:// or postgresql://, got {other}://"
            )));
        }
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| {
            ConnectorError::Config("URL has no host (Unix sockets are not supported)".into())
        })?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = url.port().unwrap_or(5432);
    let user = decode(url.username())?;
    if user.is_empty() {
        return Err(ConnectorError::Config(
            "URL has no user name (postgres://USER@host/db)".into(),
        ));
    }
    let password = match url.password() {
        Some(p) => Some(SecretString::from(decode(p)?)),
        None => None,
    };
    let path = url.path().trim_start_matches('/');
    let dbname = if path.is_empty() {
        user.clone()
    } else {
        decode(path)?
    };
    if dbname.contains('/') {
        return Err(ConnectorError::Config(
            "database name must not contain '/'".into(),
        ));
    }

    let mut sslmode = SslMode::default();
    let mut ssl_root_cert = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "sslmode" => sslmode = v.parse()?,
            "sslrootcert" => ssl_root_cert = Some(v.into_owned()),
            "application_name" | "connect_timeout" => {} // StrataDB sets its own values
            "options" => {
                return Err(ConnectorError::Config(
                    "URL parameter 'options' is not allowed: StrataDB sets session options itself \
                     to keep the connection read-only"
                        .into(),
                ));
            }
            other => {
                return Err(ConnectorError::Config(format!(
                    "unsupported URL parameter '{other}' (allowed: {})",
                    ALLOWED_PARAMS.join(", ")
                )));
            }
        }
    }
    Ok(ParsedUrl {
        config: ConnectionConfig {
            host,
            port,
            dbname,
            user,
            sslmode,
            ssl_root_cert,
        },
        password,
    })
}

/// Parse and summarise without exposing the password.
pub fn preview(input: &str) -> Result<UrlPreview, ConnectorError> {
    let p = parse_postgres_url(input)?;
    Ok(UrlPreview {
        redacted: redact(input),
        has_password: p.password.is_some(),
        host: p.config.host,
        port: p.config.port,
        dbname: p.config.dbname,
        user: p.config.user,
        sslmode: p.config.sslmode.as_str().to_owned(),
    })
}

/// Replace a URL's password with `***`. Inputs that don't parse are fully masked.
pub fn redact(input: &str) -> String {
    match Url::parse(input.trim()) {
        Ok(mut u) => {
            if u.password().is_some() {
                let _ = u.set_password(Some("***"));
            }
            u.to_string()
        }
        Err(_) => "<unparseable URL>".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn parses_full_url() {
        let p = parse_postgres_url(
            "postgres://ro%40corp:p%2Fss%20w@db.internal:6543/app_db?sslmode=verify-full&sslrootcert=/etc/ca.pem",
        )
        .expect("parse");
        assert_eq!(p.config.host, "db.internal");
        assert_eq!(p.config.port, 6543);
        assert_eq!(p.config.user, "ro@corp");
        assert_eq!(p.config.dbname, "app_db");
        assert_eq!(p.config.sslmode, SslMode::VerifyFull);
        assert_eq!(p.config.ssl_root_cert.as_deref(), Some("/etc/ca.pem"));
        assert_eq!(
            p.password
                .as_ref()
                .map(|s| s.expose_secret().to_owned())
                .as_deref(),
            Some("p/ss w")
        );
    }

    #[test]
    fn defaults() {
        let p = parse_postgres_url("postgresql://alice@localhost").expect("parse");
        assert_eq!(p.config.port, 5432);
        assert_eq!(p.config.dbname, "alice", "libpq default: dbname = user");
        assert_eq!(p.config.sslmode, SslMode::Prefer);
        assert!(p.password.is_none());
    }

    #[test]
    fn ipv6_host() {
        let p = parse_postgres_url("postgres://u@[::1]:5433/d").expect("parse");
        assert_eq!(p.config.host, "::1");
        assert_eq!(p.config.port, 5433);
    }

    #[test]
    fn rejects_dangerous_or_unknown_params() {
        let e =
            parse_postgres_url("postgres://u@h/d?options=-c%20default_transaction_read_only%3Doff")
                .expect_err("options must be rejected");
        assert!(e.to_string().contains("options"));
        assert!(parse_postgres_url("postgres://u@h/d?target_session_attrs=read-write").is_err());
        assert!(parse_postgres_url("postgres://u@h/d?sslmode=bogus").is_err());
    }

    #[test]
    fn rejects_bad_urls() {
        assert!(parse_postgres_url("mysql://u@h/d").is_err());
        assert!(parse_postgres_url("postgres:///d").is_err());
        assert!(parse_postgres_url("postgres://h/d").is_err(), "no user");
        assert!(parse_postgres_url("not a url").is_err());
    }

    #[test]
    fn preview_never_contains_password() {
        let v = preview("postgres://u:supersecret@h:1/d").expect("preview");
        assert!(v.has_password);
        assert!(!v.redacted.contains("supersecret"));
        assert!(v.redacted.contains("***"));
        let dbg = format!(
            "{:?}",
            parse_postgres_url("postgres://u:supersecret@h/d").expect("p")
        );
        assert!(
            !dbg.contains("supersecret"),
            "Debug output must not leak the password"
        );
        assert_eq!(redact("::nonsense::"), "<unparseable URL>");
    }
}
