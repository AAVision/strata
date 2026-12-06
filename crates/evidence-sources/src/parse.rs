//! Turn a raw log line into level / message / fields. Formats recognised:
//! JSON objects, the AWS Lambda runtime format (`[LEVEL]\tTIME\tREQUEST_ID\tMSG`),
//! Lambda platform lines (`START RequestId: …`), and plain text with a level word.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::Level;

/// JSON nesting kept; deeper values are replaced by a marker.
pub const MAX_JSON_DEPTH: usize = 16;
/// Top-level keys kept from a JSON object.
pub const MAX_JSON_KEYS: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub level: Option<Level>,
    pub message: String,
    pub fields: Option<Value>,
    /// Timestamp from a field, as Unix ms, with the field name.
    pub field_ts: Option<(i64, String)>,
    /// Request id found by a format rule (Lambda).
    pub format_request_id: Option<String>,
}

const LEVEL_KEYS: &[&str] = &[
    "level",
    "levelname",
    "severity",
    "log.level",
    "lvl",
    "loglevel",
    "level_name",
];
const MESSAGE_KEYS: &[&str] = &["message", "msg", "event", "log", "text"];
const TS_KEYS: &[&str] = &[
    "timestamp",
    "time",
    "ts",
    "@timestamp",
    "asctime",
    "datetime",
];

static LAMBDA_RUNTIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[(TRACE|DEBUG|INFO|WARN|WARNING|ERROR|CRITICAL|FATAL)\]\t(\S+)\t([0-9a-fA-F-]{36})\t(?s)(.*)$")
        .expect("valid regex")
});
static LAMBDA_PLATFORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(START|END|REPORT|INIT_START) RequestId: ([0-9a-fA-F-]{36})")
        .expect("valid regex")
});
static PLAIN_LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    // A level word near the start of the line, as most logging formats put it.
    Regex::new(
        r"(?i)^.{0,64}?\b(TRACE|DEBUG|INFO|NOTICE|WARN|WARNING|ERROR|CRITICAL|FATAL|PANIC)\b",
    )
    .expect("valid regex")
});

fn get_path<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(x) = v.get(key) {
        return Some(x);
    }
    // dotted keys like "log.level"
    let mut cur = v;
    for part in key.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Bound depth and width of a JSON value.
pub fn bound_json(v: Value, depth: usize) -> Value {
    if depth >= MAX_JSON_DEPTH {
        return Value::String("<truncated: nested too deep>".into());
    }
    match v {
        Value::Object(map) => {
            let n = map.len();
            let mut out = serde_json::Map::new();
            for (k, val) in map.into_iter().take(MAX_JSON_KEYS) {
                out.insert(k, bound_json(val, depth + 1));
            }
            if n > MAX_JSON_KEYS {
                out.insert("_truncated_keys".into(), Value::from(n - MAX_JSON_KEYS));
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            let n = items.len();
            let mut out: Vec<Value> = items
                .into_iter()
                .take(MAX_JSON_KEYS)
                .map(|x| bound_json(x, depth + 1))
                .collect();
            if n > MAX_JSON_KEYS {
                out.push(Value::String(format!("<{} more items>", n - MAX_JSON_KEYS)));
            }
            Value::Array(out)
        }
        other => other,
    }
}

/// Parse an ISO-8601 / RFC 3339 timestamp or an epoch number into Unix ms.
pub fn parse_ts(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            let f = n.as_f64()?;
            // seconds, ms, µs or ns since epoch, by magnitude
            let ms = if f > 1e17 {
                f / 1e6
            } else if f > 1e14 {
                f / 1e3
            } else if f > 1e11 {
                f
            } else {
                f * 1e3
            };
            Some(ms as i64)
        }
        Value::String(s) => parse_rfc3339(s),
        _ => None,
    }
}

fn parse_rfc3339(s: &str) -> Option<i64> {
    // YYYY-MM-DD[T ]HH:MM:SS[.fff][Z|±HH:MM]
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2}):(\d{2})(?:[.,](\d{1,9}))?\s*(Z|[+-]\d{2}:?\d{2})?$")
            .expect("valid regex")
    });
    let c = RE.captures(s.trim())?;
    let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (num(1)?, num(2)?, num(3)?, num(4)?, num(5)?, num(6)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let frac_ms = c
        .get(7)
        .map(|m| {
            let digits = format!("{:0<3}", m.as_str());
            digits[..3].parse::<i64>().unwrap_or(0)
        })
        .unwrap_or(0);
    let offset_min = match c.get(8).map(|m| m.as_str()) {
        None | Some("Z") => 0,
        Some(o) => {
            let sign = if o.starts_with('-') { -1 } else { 1 };
            let digits: String = o.chars().filter(char::is_ascii_digit).collect();
            let hh: i64 = digits.get(0..2)?.parse().ok()?;
            let mm: i64 = digits.get(2..4)?.parse().ok()?;
            sign * (hh * 60 + mm)
        }
    };
    let days = days_from_civil(y, mo as u32, d as u32);
    Some(((days * 86_400 + h * 3600 + mi * 60 + se) - offset_min * 60) * 1000 + frac_ms)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

static PREFIX_TS: LazyLock<Regex> = LazyLock::new(|| {
    // 2024-01-02T03:04:05Z, 2024-01-02 03:04:05,123, [2024-01-02 03:04:05.123+00:00]
    Regex::new(
        r"^\[?(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d{1,9})?(?:Z|[+-]\d{2}:?\d{2})?)",
    )
    .expect("valid regex")
});

/// Timestamp at the start of a plain-text line (UTC assumed when no offset is given).
pub fn prefix_ts(line: &str) -> Option<i64> {
    parse_rfc3339(&PREFIX_TS.captures(line)?[1])
}

/// Parse one log line.
pub fn parse_line(line: &str) -> Parsed {
    let trimmed = line.trim_start();
    // JSON object
    if trimmed.starts_with('{')
        && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed.trim_end())
    {
        let v = bound_json(Value::Object(map), 0);
        let level = LEVEL_KEYS
            .iter()
            .find_map(|k| get_path(&v, k).and_then(as_text))
            .and_then(|s| Level::parse(&s));
        let message = MESSAGE_KEYS
            .iter()
            .find_map(|k| get_path(&v, k).and_then(as_text))
            .unwrap_or_else(|| line.trim().to_owned());
        let field_ts = TS_KEYS.iter().find_map(|k| {
            get_path(&v, k)
                .and_then(parse_ts)
                .map(|t| (t, (*k).to_owned()))
        });
        // Python json loggers often put the traceback under exc_info / stack_trace.
        let message = match [
            "exc_info",
            "exception",
            "stack_trace",
            "stacktrace",
            "traceback",
        ]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        {
            Some(tb) if !message.contains(tb) => format!("{message}\n{tb}"),
            _ => message,
        };
        return Parsed {
            level,
            message,
            fields: Some(v),
            field_ts,
            format_request_id: None,
        };
    }
    // Lambda runtime: [LEVEL]\tTIMESTAMP\tREQUEST_ID\tMESSAGE
    if let Some(c) = LAMBDA_RUNTIME.captures(line) {
        let ts = parse_rfc3339(&c[2]).map(|t| (t, "lambda_timestamp".to_owned()));
        return Parsed {
            level: Level::parse(&c[1]),
            message: c[4].trim_end().to_owned(),
            fields: None,
            field_ts: ts,
            format_request_id: Some(c[3].to_owned()),
        };
    }
    if let Some(c) = LAMBDA_PLATFORM.captures(line) {
        return Parsed {
            level: Some(Level::Info),
            message: line.trim_end().to_owned(),
            fields: None,
            field_ts: None,
            format_request_id: Some(c[2].to_owned()),
        };
    }
    let level = if trimmed.starts_with("Traceback (most recent call last)") {
        Some(Level::Error)
    } else {
        PLAIN_LEVEL.captures(line).and_then(|c| Level::parse(&c[1]))
    };
    Parsed {
        level,
        message: line.trim_end().to_owned(),
        fields: None,
        field_ts: None,
        format_request_id: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_prefix_timestamps() {
        assert_eq!(
            prefix_ts("2024-01-02T03:04:05Z INFO x"),
            Some(1_704_164_645_000)
        );
        assert_eq!(
            prefix_ts("2024-01-02 03:04:05,250 ERROR y"),
            Some(1_704_164_645_250)
        );
        assert_eq!(
            prefix_ts("[2024-01-02 05:04:05+02:00] z"),
            Some(1_704_164_645_000)
        );
        assert_eq!(prefix_ts("no time here"), None);
    }

    #[test]
    fn json_log() {
        let p = parse_line(
            r#"{"level":"ERROR","message":"payment failed","order_id":42,"timestamp":"2024-05-01T10:00:00.250Z"}"#,
        );
        assert_eq!(p.level, Some(Level::Error));
        assert_eq!(p.message, "payment failed");
        assert_eq!(p.field_ts.map(|x| x.0), Some(1_714_557_600_250));
        assert_eq!(
            p.fields
                .as_ref()
                .and_then(|f| f.get("order_id"))
                .and_then(Value::as_i64),
            Some(42)
        );
    }

    #[test]
    fn json_with_nested_level_and_traceback() {
        let p = parse_line(
            r#"{"log":{"level":"warning"},"msg":"slow","exc_info":"Traceback (most recent call last):\n  File \"a.py\""}"#,
        );
        assert_eq!(p.level, Some(Level::Warn));
        assert!(p.message.starts_with("slow\nTraceback"));
    }

    #[test]
    fn lambda_formats() {
        let p = parse_line(
            "[ERROR]\t2024-05-01T10:00:00.123Z\t8f5a1b2c-0000-4000-8000-123456789abc\tKeyError: 'x'\n",
        );
        assert_eq!(p.level, Some(Level::Error));
        assert_eq!(p.message, "KeyError: 'x'");
        assert_eq!(
            p.format_request_id.as_deref(),
            Some("8f5a1b2c-0000-4000-8000-123456789abc")
        );
        let p =
            parse_line("START RequestId: 8f5a1b2c-0000-4000-8000-123456789abc Version: $LATEST");
        assert_eq!(
            p.format_request_id.as_deref(),
            Some("8f5a1b2c-0000-4000-8000-123456789abc")
        );
    }

    #[test]
    fn plain_text_levels() {
        assert_eq!(
            parse_line("2024-05-01 10:00:00,123 ERROR django.request: boom").level,
            Some(Level::Error)
        );
        assert_eq!(
            parse_line("WARNING:root:disk almost full").level,
            Some(Level::Warn)
        );
        assert_eq!(
            parse_line("Traceback (most recent call last):").level,
            Some(Level::Error)
        );
        assert_eq!(parse_line("just some text").level, None);
        // a level word far into the line is not taken as the level
        assert_eq!(
            parse_line(&format!("{} error later", "x".repeat(80))).level,
            None
        );
    }

    #[test]
    fn epoch_magnitudes() {
        assert_eq!(
            parse_ts(&Value::from(1_700_000_000)),
            Some(1_700_000_000_000)
        );
        assert_eq!(
            parse_ts(&Value::from(1_700_000_000_123i64)),
            Some(1_700_000_000_123)
        );
        assert_eq!(
            parse_ts(&Value::from(1_700_000_000_123_456i64)),
            Some(1_700_000_000_123)
        );
        assert_eq!(
            parse_ts(&Value::from("2024-01-01T00:00:00+02:00")),
            Some(1_704_060_000_000)
        );
        assert_eq!(parse_ts(&Value::from("not a date")), None);
    }

    #[test]
    fn deep_json_is_bounded() {
        let mut s = String::new();
        for _ in 0..100 {
            s.push_str("{\"a\":");
        }
        s.push('1');
        for _ in 0..100 {
            s.push('}');
        }
        let p = parse_line(&s);
        assert!(p.fields.is_some());
        assert!(
            p.fields
                .map(|f| f.to_string())
                .unwrap_or_default()
                .contains("nested too deep")
        );
    }
}
