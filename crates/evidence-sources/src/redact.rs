//! Best-effort redaction for display and export (docs/security.md §6). It is
//! pattern-based and can miss things; the UI says so (`REDACTION_BEST_EFFORT`).

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b").expect("valid regex")
});
static AWS_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").expect("valid regex"));
static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b")
        .expect("valid regex")
});
static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{12,}").expect("valid regex")
});
static SECRET_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(password|passwd|pwd|secret|api[_-]?key|access[_-]?key|token|auth|authorization|private[_-]?key|client[_-]?secret)(\x22?\s*[:=]\s*\x22?)([^\s\x22',;&]{3,})"#,
    )
    .expect("valid regex")
});
static URL_PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([a-z][a-z0-9+.-]*://[^\s:/@]+:)([^\s@/]+)(@)").expect("valid regex")
});
static CARD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:\d[ -]?){12,18}\d\b").expect("valid regex"));

const SENSITIVE_FIELD_PARTS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "private_key",
    "ssn",
    "card_number",
    "cvv",
    "iban",
];

fn luhn(digits: &str) -> bool {
    let ds: Vec<u32> = digits.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&ds.len()) {
        return false;
    }
    let mut sum = 0;
    for (i, d) in ds.iter().rev().enumerate() {
        let mut v = *d;
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum % 10 == 0
}

/// Redact secrets and personal data from free text.
pub fn redact(text: &str) -> Cow<'_, str> {
    let mut out: Cow<'_, str> = Cow::Borrowed(text);
    let mut apply = |re: &Regex, f: &dyn Fn(&Captures) -> String| {
        if re.is_match(&out) {
            let replaced = re.replace_all(&out, |c: &Captures| f(c)).into_owned();
            out = Cow::Owned(replaced);
        }
    };
    apply(&URL_PASSWORD, &|c| format!("{}<redacted>{}", &c[1], &c[3]));
    apply(&JWT, &|_| "<jwt>".into());
    apply(&BEARER, &|c| format!("{} <redacted>", &c[1]));
    apply(&AWS_KEY, &|_| "<aws-key>".into());
    apply(&SECRET_KV, &|c| format!("{}{}<redacted>", &c[1], &c[2]));
    apply(&EMAIL, &|_| "<email>".into());
    apply(&CARD, &|c| {
        if luhn(&c[0]) {
            "<card>".into()
        } else {
            c[0].to_owned()
        }
    });
    out
}

fn sensitive_key(k: &str) -> bool {
    let l = k.to_ascii_lowercase();
    SENSITIVE_FIELD_PARTS.iter().any(|p| l.contains(p))
}

/// Redact a JSON value: sensitive keys are masked, string values are redacted.
pub fn redact_json(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, val)| {
                    let nv = if sensitive_key(k) && !val.is_null() {
                        Value::String("<redacted>".into())
                    } else {
                        redact_json(val)
                    };
                    (k.clone(), nv)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(redact_json).collect()),
        Value::String(s) => Value::String(redact(s).into_owned()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_secrets() {
        let t = "user bob@example.com key AKIAIOSFODNN7EXAMPLE password=hunter22 \
                 Authorization: Bearer abcdefghijklmnop12345 \
                 jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U \
                 card 4111 1111 1111 1111 db postgres://app:s3cr3t@db:5432/x";
        let r = redact(t);
        for leaked in [
            "bob@example.com",
            "AKIAIOSFODNN7EXAMPLE",
            "hunter22",
            "abcdefghijklmnop12345",
            "eyJhbGci",
            "4111 1111 1111 1111",
            "s3cr3t",
        ] {
            assert!(!r.contains(leaked), "leaked {leaked}: {r}");
        }
        assert!(r.contains("<email>") && r.contains("<card>") && r.contains("<aws-key>"));
    }

    #[test]
    fn leaves_ordinary_numbers_and_text() {
        let t = "order 1234567890123 total 42 at 2024-05-01";
        // 13 digits but not Luhn-valid
        assert_eq!(redact(t), t);
        assert!(matches!(redact("nothing to see"), Cow::Borrowed(_)));
    }

    #[test]
    fn json_keys_and_values() {
        let v: Value = serde_json::from_str(
            r#"{"password":"x","user":{"email":"a@b.co","api_key":"k"},"n":1}"#,
        )
        .expect("json");
        let r = redact_json(&v);
        assert_eq!(r["password"], "<redacted>");
        assert_eq!(r["user"]["api_key"], "<redacted>");
        assert_eq!(r["user"]["email"], "<email>");
        assert_eq!(r["n"], 1);
    }
}
