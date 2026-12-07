//! Per-window column summaries (`sampling-and-signatures.md` §5).
//!
//! Sampled rows exist only while a window is processed; they are reduced to a
//! fixed-size [`ColumnSummary`] holding counts, keyed value hashes, shapes,
//! magnitude bins and JSON key paths. Raw values are never kept, except
//! optional transient labels (`labels`) that are never serialized.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::hash::ValueHasher;
use crate::shape::shape;

pub const TOP_VALUES: usize = 16;
pub const TOP_SHAPES: usize = 8;
pub const TOP_KEYS: usize = 32;
/// Bucket id used for "everything not in the top list".
pub const OTHER: u64 = u64::MAX;
/// Values longer than this are truncated before hashing and shaping.
pub const MAX_VALUE_CHARS: usize = 256;
/// JSON text longer than this is truncated by the query and counted as unparsed.
pub const MAX_JSON_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColKind {
    Text,
    Numeric,
    Json,
    Bool,
    Time,
    Uuid,
    /// Arrays, ranges, enums and other types: summarised as text.
    Other,
}

impl ColKind {
    pub fn from_pg_type(t: &str) -> Option<Self> {
        let t = t.to_ascii_lowercase();
        Some(match t.as_str() {
            "text" | "name" | "citext" => ColKind::Text,
            "bigint" | "integer" | "smallint" | "real" | "double precision" => ColKind::Numeric,
            "json" | "jsonb" => ColKind::Json,
            "boolean" => ColKind::Bool,
            "uuid" => ColKind::Uuid,
            "date" => ColKind::Time,
            "bytea" | "tsvector" | "tsquery" | "xml" | "oid" => return None,
            _ if t.starts_with("character")
                || t.starts_with("varchar")
                || t.starts_with("char") =>
            {
                ColKind::Text
            }
            _ if t.starts_with("numeric") || t.starts_with("decimal") => ColKind::Numeric,
            _ if t.starts_with("timestamp")
                || t.starts_with("time")
                || t.starts_with("interval") =>
            {
                ColKind::Time
            }
            _ => ColKind::Other,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub name: String,
    pub kind: ColKind,
}

/// One sampled row: the axis value and the column values as text.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub axis: i64,
    pub values: Vec<Option<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Traits {
    pub leading_ws: u32,
    pub trailing_ws: u32,
    pub double_space: u32,
    pub non_ascii: u32,
    pub empty: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Numeric {
    /// Values that parsed as numbers.
    pub parsed: u32,
    pub integers: u32,
    pub divisible_by_100: u32,
    /// `floor(log10(|x|))` → count; zero goes to bin -99.
    pub magnitude: Vec<(i16, u32)>,
    pub negatives: u32,
    /// Sum of parsed values (mean = sum / parsed), for monotone-sequence detection.
    pub sum: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Json {
    pub parsed: u32,
    pub unparsed: u32,
    /// Key path label → rows containing it. Labels are the key path when it looks
    /// like an identifier (`user_id`, `props.plan`), otherwise a hash label.
    pub keys: Vec<(String, u32)>,
    pub keys_other: u32,
    /// Top-level JSON type → count (`object`, `array`, `string`, ...).
    pub types: Vec<(String, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColumnSummary {
    pub n: u32,
    pub nulls: u32,
    /// Distinct non-null values in the sample (exact; the sample is bounded).
    pub distinct: u32,
    pub values: Vec<(u64, u32)>,
    pub values_other: u32,
    pub shapes: Vec<(String, u32)>,
    pub shapes_other: u32,
    pub traits: Traits,
    pub len_min: u32,
    pub len_max: u32,
    pub len_sum: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numeric: Option<Numeric>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<Json>,
    /// Transient value labels (hash → text) for live display. Never serialized,
    /// never persisted (ADR-0004).
    #[serde(skip)]
    pub labels: HashMap<u64, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowSummary {
    pub lo: i64,
    pub hi: i64,
    pub rows: u32,
    pub columns: Vec<ColumnSummary>,
}

fn top_n<K: Clone + Ord>(map: HashMap<K, u32>, n: usize) -> (Vec<(K, u32)>, u32) {
    let mut v: Vec<(K, u32)> = map.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let other = v.iter().skip(n).map(|(_, c)| *c).sum();
    v.truncate(n);
    (v, other)
}

pub fn truncate_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

fn is_ident(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 64
        && k.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$' || c == '@')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$' | '@'))
}

fn json_type(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Collect key paths to depth 2 (`a`, `a.b`), at most 64 per row.
fn key_paths(v: &serde_json::Value, hasher: &ValueHasher, out: &mut Vec<String>) {
    let serde_json::Value::Object(map) = v else {
        return;
    };
    for (k, child) in map {
        if out.len() >= 64 {
            return;
        }
        let kl = if is_ident(k) {
            k.clone()
        } else {
            crate::hash::label(hasher.hash(k))
        };
        if let serde_json::Value::Object(inner) = child {
            for ik in inner.keys() {
                if out.len() >= 64 {
                    break;
                }
                let il = if is_ident(ik) {
                    ik.clone()
                } else {
                    crate::hash::label(hasher.hash(ik))
                };
                out.push(format!("{kl}.{il}"));
            }
        }
        out.push(kl);
    }
}

/// Reduce the sampled values of one column in one window to a summary.
pub fn summarize_column(
    kind: ColKind,
    values: impl Iterator<Item = Option<String>>,
    hasher: &ValueHasher,
    keep_labels: bool,
) -> ColumnSummary {
    let mut s = ColumnSummary {
        len_min: u32::MAX,
        ..ColumnSummary::default()
    };
    let mut vals: HashMap<u64, u32> = HashMap::new();
    let mut labels: HashMap<u64, String> = HashMap::new();
    let mut shapes: HashMap<String, u32> = HashMap::new();
    let mut num = Numeric::default();
    let mut mags: HashMap<i16, u32> = HashMap::new();
    let mut js = Json::default();
    let mut keys: HashMap<String, u32> = HashMap::new();
    let mut jtypes: HashMap<String, u32> = HashMap::new();
    let mut paths = Vec::new();

    for v in values {
        s.n += 1;
        let Some(raw) = v else {
            s.nulls += 1;
            continue;
        };
        let full_len = raw.chars().count() as u32;
        s.len_min = s.len_min.min(full_len);
        s.len_max = s.len_max.max(full_len);
        s.len_sum += u64::from(full_len);
        let t = truncate_chars(&raw, MAX_VALUE_CHARS);
        if t.is_empty() {
            s.traits.empty += 1;
        }
        if t.starts_with(char::is_whitespace) {
            s.traits.leading_ws += 1;
        }
        if t.ends_with(char::is_whitespace) {
            s.traits.trailing_ws += 1;
        }
        if t.contains("  ") {
            s.traits.double_space += 1;
        }
        if !t.is_ascii() {
            s.traits.non_ascii += 1;
        }
        let h = hasher.hash(t);
        *vals.entry(h).or_default() += 1;
        if keep_labels && labels.len() < 256 {
            labels.entry(h).or_insert_with(|| t.to_owned());
        }
        if kind != ColKind::Json {
            *shapes.entry(shape(t)).or_default() += 1;
        }
        match kind {
            ColKind::Numeric => {
                if let Ok(x) = t.trim().parse::<f64>()
                    && x.is_finite()
                {
                    num.parsed += 1;
                    if x.fract() == 0.0 {
                        num.integers += 1;
                        if (x % 100.0) == 0.0 {
                            num.divisible_by_100 += 1;
                        }
                    }
                    if x < 0.0 {
                        num.negatives += 1;
                    }
                    num.sum += x;
                    let bin = if x == 0.0 {
                        -99
                    } else {
                        x.abs().log10().floor().clamp(-60.0, 60.0) as i16
                    };
                    *mags.entry(bin).or_default() += 1;
                }
            }
            ColKind::Json => match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(j) => {
                    js.parsed += 1;
                    *jtypes.entry(json_type(&j).to_owned()).or_default() += 1;
                    paths.clear();
                    key_paths(&j, hasher, &mut paths);
                    paths.sort_unstable();
                    paths.dedup();
                    for p in paths.drain(..) {
                        *keys.entry(p).or_default() += 1;
                    }
                    *shapes.entry(format!("json:{}", json_type(&j))).or_default() += 1;
                }
                Err(_) => {
                    js.unparsed += 1;
                    *shapes.entry("json:unparsed".into()).or_default() += 1;
                }
            },
            _ => {}
        }
    }
    if s.len_min == u32::MAX {
        s.len_min = 0;
    }
    s.distinct = vals.len() as u32;
    let (v, vo) = top_n(vals, TOP_VALUES);
    if keep_labels {
        s.labels = v
            .iter()
            .filter_map(|(h, _)| labels.get(h).map(|l| (*h, l.clone())))
            .collect();
    }
    s.values = v;
    s.values_other = vo;
    let (sh, so) = top_n(shapes, TOP_SHAPES);
    s.shapes = sh;
    s.shapes_other = so;
    if kind == ColKind::Numeric {
        let (m, _) = top_n(mags, 64);
        num.magnitude = m;
        s.numeric = Some(num);
    }
    if kind == ColKind::Json {
        let (k, ko) = top_n(keys, TOP_KEYS);
        js.keys = k;
        js.keys_other = ko;
        js.types = top_n(jtypes, 8).0;
        s.json = Some(js);
    }
    s
}

/// Summarise one window of sampled rows.
pub fn summarize_window(
    lo: i64,
    hi: i64,
    specs: &[ColumnSpec],
    rows: &[Row],
    hasher: &ValueHasher,
    keep_labels: bool,
) -> WindowSummary {
    let columns = specs
        .iter()
        .enumerate()
        .map(|(i, spec)| {
            summarize_column(
                spec.kind,
                rows.iter().map(|r| r.values.get(i).cloned().flatten()),
                hasher,
                keep_labels,
            )
        })
        .collect();
    WindowSummary {
        lo,
        hi,
        rows: rows.len() as u32,
        columns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h() -> ValueHasher {
        ValueHasher::new([7; 32])
    }

    #[test]
    fn text_summary_counts() {
        let vals = ["paid", "paid", "pending", " x", "y ", "é"]
            .iter()
            .map(|s| Some((*s).to_owned()))
            .chain([None]);
        let s = summarize_column(ColKind::Text, vals, &h(), false);
        assert_eq!((s.n, s.nulls, s.distinct), (7, 1, 5));
        assert_eq!(s.values[0].1, 2);
        assert_eq!(s.traits.leading_ws, 1);
        assert_eq!(s.traits.trailing_ws, 1);
        assert_eq!(s.traits.non_ascii, 1);
        assert!(s.labels.is_empty());
        let json = serde_json::to_string(&s).expect("json");
        assert!(
            !json.contains("paid"),
            "raw values must not be serialized: {json}"
        );
    }

    #[test]
    fn labels_are_transient() {
        let s = summarize_column(
            ColKind::Text,
            [Some("secret".to_owned())].into_iter(),
            &h(),
            true,
        );
        assert_eq!(s.labels.values().next().map(String::as_str), Some("secret"));
        assert!(!serde_json::to_string(&s).expect("json").contains("secret"));
    }

    #[test]
    fn numeric_and_json() {
        let s = summarize_column(
            ColKind::Numeric,
            ["1999.00", "500", "0", "12.5"]
                .iter()
                .map(|v| Some((*v).to_owned())),
            &h(),
            false,
        );
        let n = s.numeric.expect("numeric");
        assert_eq!((n.parsed, n.integers, n.divisible_by_100), (4, 3, 2));
        assert!(n.magnitude.contains(&(3, 1)) && n.magnitude.contains(&(-99, 1)));

        let s = summarize_column(
            ColKind::Json,
            [
                r#"{"userId":1,"props":{"plan":"a"}}"#,
                "{bad",
                r#"{"user id":2}"#,
            ]
            .iter()
            .map(|v| Some((*v).to_owned())),
            &h(),
            false,
        );
        let j = s.json.expect("json");
        assert_eq!((j.parsed, j.unparsed), (2, 1));
        let names: Vec<&str> = j.keys.iter().map(|(k, _)| k.as_str()).collect();
        assert!(names.contains(&"userId") && names.contains(&"props.plan"));
        assert!(
            !names.contains(&"user id"),
            "non-identifier keys are hashed"
        );
    }
}
