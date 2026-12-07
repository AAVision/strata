//! Email cleaning rules, written twice from the same regex strings: once in
//! Rust (the specification, unit- and property-tested) and once as SQL
//! expressions (what runs in PostgreSQL, both in read-only previews and in the
//! generated migration). [`crate::selfcheck`] runs [`CORPUS`] through both on
//! the connected server and reports any disagreement.
//!
//! Everything is deliberately locale-independent: whitespace is an explicit
//! list (not `[[:space:]]`, which follows the server locale), lowercasing is
//! ASCII-only `translate` (not `lower`, which follows the collation), and
//! the validity pattern lists ASCII ranges with case-sensitive `~`.
//!
//! The rules never guess: a value with two addresses, or one that is not a
//! valid address after cleaning, is reported for a person and never changed.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Whitespace characters trimmed from both ends (inside a bracket expression).
/// ASCII whitespace, no-break spaces and the Unicode space separators.
pub const SPACE: &str = r" \t\n\r\f\v\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000";
/// Invisible characters removed anywhere (zero-width spaces/joiners, word joiner, BOM).
pub const INVISIBLE: &str = r"\u200B\u200C\u200D\u2060\uFEFF";

fn trim_pattern() -> String {
    format!("^[{SPACE}]+|[{SPACE}]+$")
}
fn angle_pattern() -> String {
    format!("^[^<>]*<[{SPACE}]*([^<>{SPACE}]+)[{SPACE}]*>$")
}
const MAILTO: &str = "^[Mm][Aa][Ii][Ll][Tt][Oo]:";
/// A practical address check (RFC 5321 sizes, dot-atom local part, LDH domain
/// labels, at least one dot in the domain). ASCII only: internationalised
/// addresses are reported for review rather than changed.
pub const VALID: &str = r"^[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?(\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+$";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";

#[allow(clippy::expect_used)]
fn re(p: &str) -> Regex {
    Regex::new(p).expect("static email pattern compiles")
}
static RE_INVISIBLE: LazyLock<Regex> = LazyLock::new(|| re(&format!("[{INVISIBLE}]")));
static RE_TRIM: LazyLock<Regex> = LazyLock::new(|| re(&trim_pattern()));
static RE_ANGLE: LazyLock<Regex> = LazyLock::new(|| re(&angle_pattern()));
static RE_MAILTO: LazyLock<Regex> = LazyLock::new(|| re(MAILTO));
static RE_MAILTO_ANY: LazyLock<Regex> = LazyLock::new(|| re("[Mm][Aa][Ii][Ll][Tt][Oo]:"));
static RE_VALID: LazyLock<Regex> = LazyLock::new(|| re(VALID));

/// How to lowercase a cleaned address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LowerMode {
    /// `John.Doe@Example.COM` → `john.doe@example.com`. Every major provider
    /// treats the local part case-insensitively.
    #[default]
    Whole,
    /// `John.Doe@Example.COM` → `John.Doe@example.com` (strict RFC reading).
    DomainOnly,
}

/// What one stored value is, and what cleaning would do to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Null,
    /// Empty, or only whitespace / invisible characters.
    Empty,
    /// Already exactly the cleaned form.
    Clean,
    /// Fixable: contains zero-width characters or a BOM.
    FixInvisible,
    /// Fixable: `Jane Doe <jane@x.com>`.
    FixName,
    /// Fixable: `mailto:jane@x.com`.
    FixMailto,
    /// Fixable: leading/trailing spaces.
    FixSpace,
    /// Fixable: only upper-case letters differ.
    FixCase,
    /// Needs a person: more than one `@` (two addresses in one field).
    Multiple,
    /// Needs a person: not a valid address after cleaning.
    Invalid,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::Null,
        Category::Empty,
        Category::Clean,
        Category::FixInvisible,
        Category::FixName,
        Category::FixMailto,
        Category::FixSpace,
        Category::FixCase,
        Category::Multiple,
        Category::Invalid,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Null => "null",
            Category::Empty => "empty",
            Category::Clean => "clean",
            Category::FixInvisible => "fix_invisible",
            Category::FixName => "fix_name",
            Category::FixMailto => "fix_mailto",
            Category::FixSpace => "fix_space",
            Category::FixCase => "fix_case",
            Category::Multiple => "multiple",
            Category::Invalid => "invalid",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// Clean or fixable: the cleaned value is a valid address.
    pub fn is_ok(self) -> bool {
        self == Category::Clean || self.is_fix()
    }

    pub fn is_fix(self) -> bool {
        matches!(
            self,
            Category::FixInvisible
                | Category::FixName
                | Category::FixMailto
                | Category::FixSpace
                | Category::FixCase
        )
    }
}

fn strip_invisible(x: &str) -> String {
    RE_INVISIBLE.replace_all(x, "").into_owned()
}
fn trim(x: &str) -> String {
    RE_TRIM.replace_all(x, "").into_owned()
}
fn angle(x: &str) -> String {
    RE_ANGLE.replace(x, "$1").into_owned()
}
fn mailto(x: &str) -> String {
    RE_MAILTO.replace(x, "").into_owned()
}
fn lower(x: &str, mode: LowerMode) -> String {
    match mode {
        LowerMode::Whole => x.to_ascii_lowercase(),
        LowerMode::DomainOnly => match x.find('@') {
            // Same as the SQL: text before the first '@', then everything
            // after the first '@' lowercased.
            Some(i) => format!("{}@{}", &x[..i], x[i + 1..].to_ascii_lowercase()),
            None => x.to_owned(),
        },
    }
}

/// After invisible-strip and trim: the rest of the pipeline.
fn norm_after_trim(t1: &str, mode: LowerMode) -> String {
    lower(&trim(&mailto(&trim(&angle(t1)))), mode)
}

/// The cleaned form of a value (whether or not it is valid).
pub fn normalize(x: &str, mode: LowerMode) -> String {
    norm_after_trim(&trim(&strip_invisible(x)), mode)
}

pub fn is_valid(n: &str) -> bool {
    RE_VALID.is_match(n)
        && !n.contains("..")
        && !n.starts_with('.')
        && !n.contains(".@")
        && n.chars().count() <= 254
}

fn at_count(s: &str) -> usize {
    s.chars().filter(|c| *c == '@').count()
}

pub fn classify(x: Option<&str>, mode: LowerMode) -> Category {
    let Some(x) = x else {
        return Category::Null;
    };
    let z = strip_invisible(x);
    let t1 = trim(&z);
    if t1.is_empty() {
        return Category::Empty;
    }
    if at_count(&t1) > 1 {
        return Category::Multiple;
    }
    let n = norm_after_trim(&t1, mode);
    if !is_valid(&n) {
        return Category::Invalid;
    }
    if n == x {
        Category::Clean
    } else if z != x {
        Category::FixInvisible
    } else if t1.contains('<') {
        Category::FixName
    } else if RE_MAILTO_ANY.is_match(&t1) {
        Category::FixMailto
    } else if t1 != z {
        Category::FixSpace
    } else {
        Category::FixCase
    }
}

// ---------------------------------------------------------------- SQL ----

/// A SQL string literal ('' doubling). Callers pass only fixed patterns and
/// identifiers' text; row values are never interpolated.
pub fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn sql_strip_invisible(x: &str) -> String {
    format!(
        "regexp_replace({x}, {}, '', 'g')",
        lit(&format!("[{INVISIBLE}]"))
    )
}
pub fn sql_trim(x: &str) -> String {
    format!("regexp_replace({x}, {}, '', 'g')", lit(&trim_pattern()))
}
fn sql_angle(x: &str) -> String {
    format!("regexp_replace({x}, {}, '\\1')", lit(&angle_pattern()))
}
fn sql_mailto(x: &str) -> String {
    format!("regexp_replace({x}, {}, '')", lit(MAILTO))
}
fn sql_ascii_lower(x: &str) -> String {
    format!("translate({x}, {}, {})", lit(UPPER), lit(LOWER))
}
fn sql_lower(x: &str, mode: LowerMode) -> String {
    match mode {
        LowerMode::Whole => sql_ascii_lower(x),
        LowerMode::DomainOnly => format!(
            "(CASE WHEN {x} LIKE '%@%' THEN regexp_replace({x}, '@.*$', '') || '@' || {} ELSE {x} END)",
            sql_ascii_lower(&format!("regexp_replace({x}, '^[^@]*@', '')"))
        ),
    }
}

/// SQL for [`norm_after_trim`]: `t1` is an already invisible-stripped, trimmed text expression.
pub fn sql_norm_after_trim(t1: &str, mode: LowerMode) -> String {
    sql_lower(&sql_trim(&sql_mailto(&sql_trim(&sql_angle(t1)))), mode)
}

/// SQL for [`normalize`] of a text expression.
pub fn sql_normalize(x: &str, mode: LowerMode) -> String {
    sql_norm_after_trim(&sql_trim(&sql_strip_invisible(x)), mode)
}

/// SQL for [`is_valid`] of a text expression (true/false; NULL only for NULL input).
pub fn sql_is_valid(n: &str) -> String {
    format!(
        "({n} ~ {} AND {n} !~ '\\.\\.' AND {n} !~ '^\\.' AND {n} !~ '\\.@' AND length({n}) <= 254)",
        lit(VALID)
    )
}

/// The `CROSS JOIN LATERAL` chain that classifies `expr` once per row. The
/// raw text is taken with `COLLATE "C"`, so equality, `LIKE` and `GROUP BY`
/// compare bytes even on case-insensitive (nondeterministic) collations. Adds,
/// with prefix `p`: `{p}r.x` (raw text), `{p}z.z`, `{p}t.t1`, `{p}n.n`
/// (cleaned), `{p}k.cat` (category name) and `{p}k.ok` (clean or fixable).
pub fn sql_laterals(expr: &str, p: &str, mode: LowerMode) -> String {
    let at = |s: &str| format!("(length({s}) - length(replace({s}, '@', '')))");
    let cat = format!(
        "CASE WHEN {p}r.x IS NULL THEN 'null' \
         WHEN {p}t.t1 = '' THEN 'empty' \
         WHEN {at_t1} > 1 THEN 'multiple' \
         WHEN NOT {valid} THEN 'invalid' \
         WHEN {p}n.n = {p}r.x THEN 'clean' \
         WHEN {p}z.z <> {p}r.x THEN 'fix_invisible' \
         WHEN strpos_lt THEN 'fix_name' \
         WHEN {p}t.t1 ~ '[Mm][Aa][Ii][Ll][Tt][Oo]:' THEN 'fix_mailto' \
         WHEN {p}t.t1 <> {p}z.z THEN 'fix_space' \
         ELSE 'fix_case' END",
        at_t1 = at(&format!("{p}t.t1")),
        valid = sql_is_valid(&format!("{p}n.n")),
    )
    .replace("strpos_lt", &format!("{p}t.t1 LIKE '%<%'"));
    format!(
        " CROSS JOIN LATERAL (SELECT ({expr})::text COLLATE \"C\" AS x) AS {p}r \
         CROSS JOIN LATERAL (SELECT {z} AS z) AS {p}z \
         CROSS JOIN LATERAL (SELECT {t} AS t1) AS {p}t \
         CROSS JOIN LATERAL (SELECT {n} AS n) AS {p}n \
         CROSS JOIN LATERAL (SELECT c.cat, c.cat IN ('clean','fix_invisible','fix_name','fix_mailto','fix_space','fix_case') AS ok FROM (SELECT {cat} AS cat) AS c) AS {p}k",
        z = sql_strip_invisible(&format!("{p}r.x")),
        t = sql_trim(&format!("{p}z.z")),
        n = sql_norm_after_trim(&format!("{p}t.t1"), mode),
    )
}

/// Tricky inputs: every rule, every category, and look-alikes that must not
/// be "fixed". Run through PostgreSQL by the self-check.
pub const CORPUS: &[&str] = &[
    "jane@example.com",
    "Jane@Example.com",
    "JANE@EXAMPLE.COM",
    "  jane@example.com",
    "jane@example.com  ",
    "\tjane@example.com\n",
    "\u{00A0}jane@example.com\u{00A0}",
    "\u{3000}jane@example.com",
    "\u{200B}jane@example.com",
    "jane@exa\u{200B}mple.com",
    "\u{FEFF}jane@example.com",
    "Jane Doe <jane@example.com>",
    "\"Doe, Jane\" <Jane@Example.com>",
    "<jane@example.com>",
    "Jane < jane@example.com >",
    "mailto:jane@example.com",
    "MAILTO:Jane@Example.com",
    "Jane <mailto:jane@example.com>",
    "jane+news@example.co.uk",
    "jane.o'neil@example.com",
    "j@x.io",
    "first.last@sub.domain-x.example",
    "a!#$%&'*+/=?^_`{|}~-z@example.com",
    "",
    "   ",
    "\u{200B}",
    "jane@example.com; john@example.com",
    "jane@example.com, john@example.com",
    "jane@@example.com",
    "jane",
    "jane@",
    "@example.com",
    "jane@example",
    "jane@localhost",
    "jane@example..com",
    "jane..doe@example.com",
    ".jane@example.com",
    "jane.@example.com",
    "jane doe@example.com",
    "jane@exa mple.com",
    "jane@-example.com",
    "jane@example-.com",
    "jane@example.com.",
    "jané@example.com",
    "jane@exämple.com",
    "jane@xn--exmple-cua.com",
    "Jane Doe",
    "jane@example.com>",
    "<jane@example.com",
    "jane@example.com (work)",
    "N/A",
    "null",
    "\u{212A}ate@example.com",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@example.com",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@example.com",
    "Jane@Example.COM",
];

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn cat(x: &str) -> Category {
        classify(Some(x), LowerMode::Whole)
    }

    #[test]
    fn categories() {
        assert_eq!(classify(None, LowerMode::Whole), Category::Null);
        assert_eq!(cat("jane@example.com"), Category::Clean);
        assert_eq!(cat("Jane@Example.com"), Category::FixCase);
        assert_eq!(cat("  jane@example.com "), Category::FixSpace);
        assert_eq!(cat("\u{00A0}jane@example.com"), Category::FixSpace);
        assert_eq!(cat("\u{200B}jane@example.com"), Category::FixInvisible);
        assert_eq!(cat("Jane Doe <jane@example.com>"), Category::FixName);
        assert_eq!(cat("\"Doe, Jane\" <Jane@Example.com>"), Category::FixName);
        assert_eq!(cat("mailto:jane@example.com"), Category::FixMailto);
        assert_eq!(cat("Jane <mailto:jane@example.com>"), Category::FixName);
        assert_eq!(cat("   "), Category::Empty);
        assert_eq!(cat("\u{200B}"), Category::Empty);
        assert_eq!(cat("a@x.com; b@x.com"), Category::Multiple);
        assert_eq!(cat("jane@@example.com"), Category::Multiple);
        for bad in [
            "jane",
            "jane@example",
            "jane@example..com",
            "jane..doe@example.com",
            ".jane@example.com",
            "jane.@example.com",
            "jane doe@example.com",
            "jane@-example.com",
            "jane@example.com.",
            "jané@example.com",
            "jane@example.com (work)",
            "jane@example.com>",
            "N/A",
            "\u{212A}ate@example.com",
        ] {
            assert_eq!(cat(bad), Category::Invalid, "{bad:?}");
        }
    }

    #[test]
    fn cleaned_forms() {
        let n = |x: &str| normalize(x, LowerMode::Whole);
        assert_eq!(n("\"Doe, Jane\" <Jane@Example.com>"), "jane@example.com");
        assert_eq!(n("Jane < jane@example.com >"), "jane@example.com");
        assert_eq!(n("MAILTO:Jane@Example.com"), "jane@example.com");
        assert_eq!(n("jane@exa\u{200B}mple.com"), "jane@example.com");
        assert_eq!(
            normalize("John.Doe@Example.COM", LowerMode::DomainOnly),
            "John.Doe@example.com"
        );
        assert_eq!(
            normalize("example.com", LowerMode::DomainOnly),
            "example.com"
        );
    }

    #[test]
    fn length_limits() {
        let local64 = format!("{}@example.com", "a".repeat(64));
        let local65 = format!("{}@example.com", "a".repeat(65));
        assert!(is_valid(&local64));
        assert!(!is_valid(&local65));
    }

    #[test]
    fn corpus_covers_every_category() {
        let mut seen: Vec<Category> = CORPUS.iter().map(|x| cat(x)).collect();
        seen.push(Category::Null);
        for c in Category::ALL {
            assert!(seen.contains(&c), "corpus misses {c:?}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]
        // Cleaning twice changes nothing, and a fixable value's cleaned form is clean.
        #[test]
        fn idempotent(x in "[ \\t\\u{a0}\\u{200b}<>\"a-zA-Z0-9.@:;,+_-]{0,30}") {
            for mode in [LowerMode::Whole, LowerMode::DomainOnly] {
                let n = normalize(&x, mode);
                prop_assert_eq!(normalize(&n, mode), n.clone());
                let c = classify(Some(&x), mode);
                if c.is_ok() {
                    prop_assert_eq!(classify(Some(&n), mode), Category::Clean);
                }
                if c == Category::Clean {
                    prop_assert_eq!(&n, &x);
                }
            }
        }
    }
}
