//! Generic match keys for any column, from strict to loose. A copy's value
//! is compared with the original at the strictest level where it matches:
//!
//! | level    | key                                         | `Jane.Doe@X.com ` matches |
//! |----------|---------------------------------------------|---------------------------|
//! | exact    | the text itself                             | `Jane.Doe@X.com `         |
//! | spaces   | invisible characters removed, outer spaces trimmed, inner runs collapsed | `Jane.Doe@X.com` |
//! | case     | spaces key, ASCII lower case                | `jane.doe@x.com`          |
//! | format   | case key with everything but a–z and 0–9 removed | `janedoexcom`        |
//!
//! Written twice like [`crate::email`]: Rust (the specification, tested) and
//! SQL (what runs), from the same patterns, locale-independent; the self-check
//! proves they agree on the connected server.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::email::{INVISIBLE, SPACE, lit, sql_strip_invisible, sql_trim};

/// How a copy's value relates to the original's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Byte-for-byte one of the original's values.
    Exact,
    /// Same after removing invisible characters and extra spaces.
    Spaces,
    /// Same after that and ignoring upper/lower case.
    Case,
    /// Same letters and digits; punctuation, dashes, brackets differ.
    Format,
    /// Not among the original's values at any level.
    Missing,
    /// Blank (empty or only spaces).
    Empty,
    /// No value (NULL).
    Null,
}

impl Level {
    pub const ALL: [Level; 7] = [
        Level::Exact,
        Level::Spaces,
        Level::Case,
        Level::Format,
        Level::Missing,
        Level::Empty,
        Level::Null,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Exact => "exact",
            Level::Spaces => "spaces",
            Level::Case => "case",
            Level::Format => "format",
            Level::Missing => "missing",
            Level::Empty => "empty",
            Level::Null => "null",
        }
    }
    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.as_str() == s)
    }
    /// Matches the original at some level.
    pub fn matched(self) -> bool {
        matches!(
            self,
            Level::Exact | Level::Spaces | Level::Case | Level::Format
        )
    }
    /// Same value written differently: fixable by aligning to the original.
    pub fn fixable(self) -> bool {
        matches!(self, Level::Spaces | Level::Case | Level::Format)
    }
}

#[allow(clippy::expect_used)]
fn re(p: &str) -> Regex {
    Regex::new(p).expect("static pattern compiles")
}
static RE_INV: LazyLock<Regex> = LazyLock::new(|| re(&format!("[{INVISIBLE}]")));
static RE_TRIM: LazyLock<Regex> = LazyLock::new(|| re(&format!("^[{SPACE}]+|[{SPACE}]+$")));
static RE_RUNS: LazyLock<Regex> = LazyLock::new(|| re(&format!("[{SPACE}]+")));
static RE_NOT_ALNUM: LazyLock<Regex> = LazyLock::new(|| re("[^a-z0-9]"));

/// Spaces key: invisible characters removed, trimmed, inner whitespace runs → one space.
pub fn key_spaces(x: &str) -> String {
    let z = RE_INV.replace_all(x, "");
    let t = RE_TRIM.replace_all(&z, "");
    RE_RUNS.replace_all(&t, " ").into_owned()
}
pub fn key_case(x: &str) -> String {
    key_spaces(x).to_ascii_lowercase()
}
pub fn key_format(x: &str) -> String {
    RE_NOT_ALNUM.replace_all(&key_case(x), "").into_owned()
}

/// The level of `x` against the original's value set (given as its keys).
pub fn level(
    x: Option<&str>,
    exact: &dyn Fn(&str) -> bool,
    spaces: &dyn Fn(&str) -> bool,
    case: &dyn Fn(&str) -> bool,
    format: &dyn Fn(&str) -> bool,
) -> Level {
    let Some(x) = x else { return Level::Null };
    let s = key_spaces(x);
    if s.is_empty() {
        Level::Empty
    } else if exact(x) {
        Level::Exact
    } else if spaces(&s) {
        Level::Spaces
    } else if case(&key_case(x)) {
        Level::Case
    } else {
        let f = key_format(x);
        if !f.is_empty() && format(&f) {
            Level::Format
        } else {
            Level::Missing
        }
    }
}

// ---------------------------------------------------------------- SQL ----

const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";

pub fn sql_key_spaces(x: &str) -> String {
    format!(
        "regexp_replace({}, {}, ' ', 'g')",
        sql_trim(&sql_strip_invisible(x)),
        lit(&format!("[{SPACE}]+"))
    )
}
pub fn sql_key_case(x: &str) -> String {
    format!(
        "translate({}, {}, {})",
        sql_key_spaces(x),
        lit(UPPER),
        lit(LOWER)
    )
}
pub fn sql_key_format(x: &str) -> String {
    format!("regexp_replace({}, '[^a-z0-9]', '', 'g')", sql_key_case(x))
}

/// The original's distinct values and their keys, computed once per query:
/// a `MATERIALIZED` CTE named `tk` with columns `v`, `s`, `c`, `f`.
pub fn sql_target_keys(table_sql: &str, expr_on_t: &str) -> String {
    format!(
        "tk AS MATERIALIZED (SELECT d.v, {s} AS s, {c} AS c, {f} AS f FROM \
         (SELECT DISTINCT ({expr_on_t})::text COLLATE \"C\" AS v FROM {table_sql} AS t WHERE ({expr_on_t}) IS NOT NULL) AS d)",
        s = sql_key_spaces("d.v"),
        c = sql_key_case("d.v"),
        f = sql_key_format("d.v"),
    )
}

/// Per-row keys of a copy's value and its [`Level`] against `tk`, as a
/// `CROSS JOIN LATERAL` chain on alias `src`: adds `r.x`, `k.s`, `k.c`, `k.f`, `k.lvl`.
pub fn sql_copy_laterals(expr_on_src: &str) -> String {
    format!(
        " CROSS JOIN LATERAL (SELECT ({expr_on_src})::text COLLATE \"C\" AS x) AS r \
         CROSS JOIN LATERAL (SELECT q.s, q.c, q.f, CASE WHEN r.x IS NULL THEN 'null' WHEN q.s = '' THEN 'empty' \
         WHEN r.x IN (SELECT v FROM tk) THEN 'exact' WHEN q.s IN (SELECT s FROM tk) THEN 'spaces' \
         WHEN q.c IN (SELECT c FROM tk) THEN 'case' WHEN q.f <> '' AND q.f IN (SELECT f FROM tk) THEN 'format' \
         ELSE 'missing' END AS lvl FROM (SELECT {s} AS s, {c} AS c, {f} AS f) AS q) AS k",
        s = sql_key_spaces("r.x"),
        c = sql_key_case("r.x"),
        f = sql_key_format("r.x"),
    )
}

/// Tricky inputs for the self-check.
pub const CORPUS: &[&str] = &[
    "Jane.Doe@Example.com",
    "  jane.doe@example.com ",
    "jane.doe@example.com",
    "\u{200B}jane.doe@example.com",
    "\u{00A0}Acme  Corp\u{00A0}",
    "ACME corp",
    "acme-corp",
    "+1 (555) 010-2030",
    "15550102030",
    "1-555-010-2030",
    "DE 1234 5678",
    "de12345678",
    "São Paulo",
    "SAO PAULO",
    "0042",
    "42",
    "",
    "   ",
    "\t\n",
    "a\u{3000}b",
    "x--y__z",
    "Kelvin\u{212A}",
    "line1\nline2",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(key_spaces("\u{00A0}Acme  Corp\u{00A0}"), "Acme Corp");
        assert_eq!(key_case("\u{00A0}Acme  Corp\u{00A0}"), "acme corp");
        assert_eq!(key_format("+1 (555) 010-2030"), "15550102030");
        assert_eq!(key_format("São Paulo"), "sopaulo");
        assert_eq!(key_case("Kelvin\u{212A}"), "kelvin\u{212A}");
        assert_eq!(key_spaces("\t\n"), "");
    }

    #[test]
    fn levels() {
        let orig = ["Jane.Doe@Example.com", "+1 (555) 010-2030"];
        let has = |f: fn(&str) -> String| move |k: &str| orig.iter().any(|o| f(o) == k);
        let exact = |x: &str| orig.contains(&x);
        let lv = |x: Option<&str>| {
            level(
                x,
                &exact,
                &has(key_spaces),
                &has(key_case),
                &has(key_format),
            )
        };
        assert_eq!(lv(Some("Jane.Doe@Example.com")), Level::Exact);
        assert_eq!(lv(Some(" Jane.Doe@Example.com\u{200B}")), Level::Spaces);
        assert_eq!(lv(Some("jane.doe@example.com")), Level::Case);
        assert_eq!(lv(Some("15550102030")), Level::Format);
        assert_eq!(lv(Some("someone@else.com")), Level::Missing);
        assert_eq!(lv(Some("  ")), Level::Empty);
        assert_eq!(lv(None), Level::Null);
        // Punctuation alone never matches by format.
        assert_eq!(lv(Some("--")), Level::Missing);
    }
}
