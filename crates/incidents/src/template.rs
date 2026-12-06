//! Message templates: literals replaced by placeholders so that messages that
//! differ only in ids, numbers or quoted values group together.

use std::sync::LazyLock;

use regex::Regex;

static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?",
            "<ts>",
        ),
        (
            r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
            "<uuid>",
        ),
        (
            r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b",
            "<email>",
        ),
        (r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", "<ip>"),
        (r"\b0x[0-9a-fA-F]+\b", "<hex>"),
        (r"\b[0-9a-fA-F]{12,}\b", "<hex>"),
        (r#""[^"\n]{0,200}""#, "\"<str>\""),
        (r"'[^'\n]{0,200}'", "'<str>'"),
        (r"\b\d+(?:\.\d+)?(?:ms|s|m|h|kb|mb|gb|%)?\b", "<n>"),
    ]
    .into_iter()
    .map(|(p, r)| (Regex::new(p).expect("valid regex"), r))
    .collect()
});

/// Maximum template length (characters).
pub const MAX_TEMPLATE: usize = 240;

/// Template of the first line of a message.
pub fn template(message: &str) -> String {
    let first = message
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut s: String = first.chars().take(MAX_TEMPLATE * 2).collect();
    for (re, rep) in RULES.iter() {
        if re.is_match(&s) {
            s = re.replace_all(&s, *rep).into_owned();
        }
    }
    let mut out: String = s.chars().take(MAX_TEMPLATE).collect();
    if s.chars().count() > MAX_TEMPLATE {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_variable_parts() {
        let a = template(
            "Charged order 1234 for user 'bob' in 35ms (req 8f5a1b2c-0000-4000-8000-123456789abc)",
        );
        let b = template(
            "Charged order 98 for user 'alice' in 7ms (req 00000000-0000-4000-8000-000000000000)",
        );
        assert_eq!(a, b);
        assert_eq!(a, "Charged order <n> for user '<str>' in <n> (req <uuid>)");
    }

    #[test]
    fn uses_first_non_empty_line_and_bounds_length() {
        assert_eq!(template("\n\nfirst 1\nsecond"), "first <n>");
        let long = "x".repeat(1000);
        assert!(template(&long).chars().count() <= MAX_TEMPLATE + 1);
    }
}
