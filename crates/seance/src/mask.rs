//! Display masking (`security.md` §6). Best-effort: sensitive column names are
//! masked entirely; other values go through the evidence-sources redactor
//! (emails, card numbers, JWTs, AWS keys, tokens).

const SENSITIVE: [&str; 12] = [
    "email", "phone", "ssn", "password", "token", "secret", "card", "iban", "address", "dob",
    "birth", "ip",
];

/// True when a column name suggests personal or secret data. `ip` matches only
/// as a whole word part (`ip`, `client_ip`, `ip_addr`), not inside `zip` or `shipped`.
pub fn sensitive_name(col: &str) -> bool {
    let lower = col.to_ascii_lowercase();
    let parts: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect();
    SENSITIVE.iter().any(|s| {
        if *s == "ip" {
            parts.contains(&"ip")
        } else {
            lower.contains(s)
        }
    })
}

/// Masked display form of a value.
pub fn mask(col: &str, value: Option<&str>) -> String {
    match value {
        None => "NULL".into(),
        Some(v) if sensitive_name(col) => {
            format!("•••• ({} chars, masked: column name)", v.chars().count())
        }
        Some(v) => {
            let r = stratadb_evidence_sources::redact::redact(v);
            let mut s: String = r.chars().take(200).collect();
            if r.chars().count() > 200 {
                s.push('…');
            }
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_values() {
        assert!(sensitive_name("email"));
        assert!(sensitive_name("customer_phone"));
        assert!(sensitive_name("client_ip"));
        assert!(!sensitive_name("zip"));
        assert!(!sensitive_name("shipped_at"));
        assert_eq!(
            mask("email", Some("a@b.c")),
            "•••• (5 chars, masked: column name)"
        );
        assert_eq!(mask("note", None), "NULL");
        assert!(!mask("note", Some("contact bob@example.com")).contains("bob@example.com"));
        assert_eq!(mask("status", Some("paid")), "paid");
    }
}
