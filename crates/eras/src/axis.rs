//! Ordering axis: choice from catalog metadata, UUIDv7 decoding and labels.
//!
//! Axis values are `i64`: microseconds since the Unix epoch for time axes,
//! the key value itself for serial axes.

use serde::{Deserialize, Serialize};
use strata_profiler::schema::Table;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisKind {
    /// A timestamp/date column.
    Timestamp,
    /// Time decoded from UUIDv7 keys (first 48 bits, milliseconds).
    Uuidv7,
    /// Integer key order: positions, not time.
    Serial,
}

impl AxisKind {
    pub fn is_time(self) -> bool {
        matches!(self, AxisKind::Timestamp | AxisKind::Uuidv7)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Axis {
    pub column: String,
    pub kind: AxisKind,
    /// Rule hits that selected this axis (shown as evidence).
    pub reasons: Vec<String>,
    /// An index starts with the axis column, so range probes are index scans.
    pub indexed: bool,
    pub user_selected: bool,
}

/// Why no axis could be chosen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoAxis {
    pub reason: String,
}

/// Creation-time names, compared after [`snake`] so `createdAt`, `CreatedOn`,
/// `dateCreated` and `creationTime` (ORM spellings) count too.
const CREATED_NAMES: &[&str] = &[
    "created_at",
    "created",
    "inserted_at",
    "inserted",
    "date_created",
    "creation_date",
    "created_on",
    "created_date",
    "created_time",
    "created_timestamp",
    "creation_time",
    "creation_timestamp",
    "create_time",
    "create_date",
    "insert_time",
    "insertion_time",
    "added_at",
    "date_added",
    "ts",
    "timestamp",
];
/// Times that change after insert (or never apply to most rows): never an axis.
const UPDATE_NAMES: &[&str] = &[
    "updated_at",
    "modified_at",
    "updated",
    "modified",
    "last_modified",
    "updated_on",
    "modified_on",
    "updated_date",
    "modified_date",
    "update_time",
    "last_updated",
    "last_update",
    "deleted_at",
    "archived_at",
    "last_seen_at",
    "last_login_at",
    "last_used_at",
    "expires_at",
];

/// `createdAt` → `created_at`, `DateCreated` → `date_created`.
fn snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if c == '-' || c == ' ' || c == '_' {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_lower = false;
        } else if c.is_ascii_uppercase() {
            if prev_lower {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

fn is_time_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.starts_with("timestamp") || t == "date"
}

fn is_int_type(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "bigint" | "integer" | "smallint" | "int8" | "int4" | "int2"
    )
}

fn leading_index(t: &Table, col: &str) -> bool {
    t.indexes
        .iter()
        .any(|i| i.valid && !i.partial && i.key_columns.first().is_some_and(|c| c == col))
}

/// Pick the axis for a table. `user_choice` wins if it names an existing column.
/// `uuid_is_v7` reports whether a sampled check found version-7 UUIDs in the PK
/// (the caller samples; pass `None` if unknown).
pub fn choose(
    t: &Table,
    user_choice: Option<&str>,
    uuid_is_v7: Option<bool>,
) -> Result<Axis, NoAxis> {
    if let Some(u) = user_choice {
        let c = t
            .columns
            .iter()
            .find(|c| c.name == u)
            .ok_or_else(|| NoAxis {
                reason: format!("column {u} does not exist"),
            })?;
        let kind = if is_time_type(&c.data_type) {
            AxisKind::Timestamp
        } else if is_int_type(&c.data_type) {
            AxisKind::Serial
        } else if c.data_type == "uuid" && uuid_is_v7 == Some(true) {
            AxisKind::Uuidv7
        } else {
            return Err(NoAxis {
                reason: format!(
                    "column {u} has type {} which has no usable order",
                    c.data_type
                ),
            });
        };
        return Ok(Axis {
            column: u.to_owned(),
            kind,
            reasons: vec!["the user chose this column".into()],
            indexed: leading_index(t, u),
            user_selected: true,
        });
    }

    // Created-at-like time columns, ranked by rule hits.
    let mut best: Option<(i32, Axis)> = None;
    for c in &t.columns {
        if !is_time_type(&c.data_type) {
            continue;
        }
        let lname = snake(&c.name);
        if UPDATE_NAMES.contains(&lname.as_str()) {
            continue;
        }
        let mut score = 0;
        let mut reasons = Vec::new();
        if CREATED_NAMES.contains(&lname.as_str()) {
            score += 3;
            reasons.push(format!("name {} matches a creation-time name", c.name));
        }
        if let Some(d) = &c.default_expr {
            let d = d.to_ascii_lowercase();
            if d.contains("now()")
                || d.contains("current_timestamp")
                || d.contains("clock_timestamp")
            {
                score += 2;
                reasons.push(format!("default is {d}"));
            }
        }
        let indexed = leading_index(t, &c.name);
        if indexed {
            score += 1;
            reasons.push("an index starts with this column".into());
        }
        if c.not_null {
            score += 1;
            reasons.push("NOT NULL".into());
        }
        if score >= 3 && best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((
                score,
                Axis {
                    column: c.name.clone(),
                    kind: AxisKind::Timestamp,
                    reasons,
                    indexed,
                    user_selected: false,
                },
            ));
        }
    }
    if let Some((_, a)) = best {
        return Ok(a);
    }

    // Primary-key fallback.
    if t.primary_key.len() == 1 {
        let pk = &t.primary_key[0];
        if let Some(c) = t.columns.iter().find(|c| &c.name == pk) {
            if c.data_type == "uuid" {
                return match uuid_is_v7 {
                    Some(true) => Ok(Axis {
                        column: pk.clone(),
                        kind: AxisKind::Uuidv7,
                        reasons: vec![
                            "no creation-time column".into(),
                            "primary key holds version-7 UUIDs (time as encoded by the ID generator)".into(),
                        ],
                        indexed: true,
                        user_selected: false,
                    }),
                    _ => Err(NoAxis {
                        reason: "no time column and the primary key is a random (non-v7) UUID; eras are not computable without a time column".into(),
                    }),
                };
            }
            if is_int_type(&c.data_type) {
                return Ok(Axis {
                    column: pk.clone(),
                    kind: AxisKind::Serial,
                    reasons: vec![
                        "no creation-time column".into(),
                        "integer primary key order (sequence caching, imports and manual ids can break monotonicity)".into(),
                    ],
                    indexed: true,
                    user_selected: false,
                });
            }
        }
    }
    Err(NoAxis {
        reason: "no creation-time column and no integer or UUIDv7 primary key".into(),
    })
}

/// Milliseconds encoded in a UUIDv7, or `None` if the text is not a version-7 UUID.
pub fn uuidv7_millis(s: &str) -> Option<i64> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    if hex.as_bytes()[12] != b'7' {
        return None;
    }
    i64::from_str_radix(&hex[..12], 16).ok()
}

/// Smallest UUID text whose v7 time prefix is `ms` (for range bounds).
pub fn uuidv7_lower_bound(ms: i64) -> String {
    let ms = ms.clamp(0, 0xFFFF_FFFF_FFFF);
    let h = format!("{ms:012x}");
    format!("{}-{}-0000-0000-000000000000", &h[..8], &h[8..12])
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// ISO-8601 UTC timestamp for a microsecond axis value.
pub fn format_micros(us: i64) -> String {
    let secs = us.div_euclid(1_000_000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem / 60) % 60,
        rem % 60
    )
}

/// Parse `YYYY-MM-DD` (UTC midnight) to microseconds.
pub fn parse_date_micros(s: &str) -> Option<i64> {
    let mut it = s.get(..10)?.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400_000_000)
}

/// Parse a PostgreSQL timestamptz text (`2020-01-02 03:04:05.123456+00`, also `T`
/// separator and `Z`) to UTC microseconds. Returns `None` for other formats.
pub fn parse_pg_timestamp(s: &str) -> Option<i64> {
    let s = s.trim();
    let day = parse_date_micros(s)?;
    if s.len() <= 10 {
        return Some(day);
    }
    let rest = &s[11..];
    let (clock, tz) = match rest.find(['+', '-', 'Z']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let mut parts = clock.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let mi: i64 = parts.next()?.parse().ok()?;
    let sec_s = parts.next().unwrap_or("0");
    let (sec, frac) = match sec_s.split_once('.') {
        Some((a, b)) => (a, b),
        None => (sec_s, ""),
    };
    let sec: i64 = sec.parse().ok()?;
    let mut micros: i64 = 0;
    for (i, c) in frac.chars().take(6).enumerate() {
        micros += i64::from(c.to_digit(10)?) * 10_i64.pow(5 - i as u32);
    }
    let mut off = 0i64;
    if let Some(sign) = tz.chars().next().filter(|c| *c == '+' || *c == '-') {
        let digits: String = tz[1..].chars().filter(char::is_ascii_digit).collect();
        let oh: i64 = digits.get(..2).unwrap_or("0").parse().ok()?;
        let om: i64 = digits.get(2..4).unwrap_or("0").parse().unwrap_or(0);
        off = (oh * 3600 + om * 60) * if sign == '+' { 1 } else { -1 };
    }
    Some(day + ((h * 3600 + mi * 60 + sec - off) * 1_000_000) + micros)
}

/// Human label for an axis value.
pub fn label(kind: AxisKind, v: i64) -> String {
    if kind.is_time() {
        format_micros(v)
    } else {
        format!("#{v}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strata_profiler::schema::{Column, Index};

    fn col(name: &str, t: &str, nn: bool, def: Option<&str>) -> Column {
        Column {
            name: name.into(),
            position: 0,
            data_type: t.into(),
            not_null: nn,
            default_expr: def.map(Into::into),
            identity: None,
            generated: None,
        }
    }

    fn table(cols: Vec<Column>, pk: &str, idx: &[&str]) -> Table {
        Table {
            oid: 1,
            schema: "s".into(),
            name: "t".into(),
            kind: "r".into(),
            is_partition: false,
            row_estimate: 1000.0,
            estimated_bytes: 0,
            frozen_xid_age: None,
            last_analyze: None,
            columns: cols,
            primary_key: vec![pk.into()],
            foreign_keys: vec![],
            indexes: idx
                .iter()
                .map(|c| Index {
                    name: format!("{c}_idx"),
                    key_columns: vec![(*c).into()],
                    unique: false,
                    primary: false,
                    valid: true,
                    partial: false,
                })
                .collect(),
        }
    }

    #[test]
    fn prefers_created_at_and_rejects_updated_at() {
        let t = table(
            vec![
                col("id", "bigint", true, None),
                col(
                    "updated_at",
                    "timestamp with time zone",
                    true,
                    Some("now()"),
                ),
                col("created_at", "timestamp with time zone", true, None),
            ],
            "id",
            &["created_at"],
        );
        let a = choose(&t, None, None).expect("axis");
        assert_eq!(a.column, "created_at");
        assert!(a.indexed);
        assert_eq!(a.kind, AxisKind::Timestamp);
    }

    #[test]
    fn orm_spellings() {
        // Prisma/TypeORM: camelCase, no DB default, uuid (v4) primary key.
        let t = table(
            vec![
                col("id", "uuid", true, None),
                col("updatedAt", "timestamp(3) without time zone", true, None),
                col("createdAt", "timestamp(3) without time zone", true, None),
                col("deletedAt", "timestamp with time zone", false, None),
            ],
            "id",
            &[],
        );
        let a = choose(&t, None, Some(false)).expect("axis");
        assert_eq!(a.column, "createdAt");
        for (name, want) in [
            ("CreatedOn", true),
            ("dateCreated", true),
            ("creationTime", true),
            ("updatedAt", false),
            ("last_login_at", false),
        ] {
            let t = table(
                vec![
                    col("id", "bigint", true, None),
                    col(name, "timestamptz", true, None),
                ],
                "id",
                &[],
            );
            let a = choose(&t, None, None).expect("axis");
            assert_eq!(a.kind == AxisKind::Timestamp, want, "{name}");
        }
    }

    #[test]
    fn uuid_fallbacks() {
        let t = table(
            vec![col("id", "uuid", true, None), col("x", "text", true, None)],
            "id",
            &[],
        );
        assert_eq!(
            choose(&t, None, Some(true)).expect("v7").kind,
            AxisKind::Uuidv7
        );
        assert!(choose(&t, None, Some(false)).is_err());
        let s = table(vec![col("id", "bigint", true, None)], "id", &[]);
        assert_eq!(
            choose(&s, None, None).expect("serial").kind,
            AxisKind::Serial
        );
        assert!(choose(&s, Some("nope"), None).is_err());
    }

    #[test]
    fn time_helpers() {
        let ms = 1_650_000_000_123;
        let lb = uuidv7_lower_bound(ms);
        assert_eq!(
            uuidv7_millis(&format!("{}7{}", &lb[..14], &lb[15..])),
            Some(ms)
        );
        assert_eq!(uuidv7_millis("0180a0a0-0000-4000-8000-000000000000"), None);
        let d = parse_date_micros("2022-07-01").expect("date");
        assert_eq!(format_micros(d), "2022-07-01T00:00:00Z");
        assert_eq!(
            parse_pg_timestamp("2022-07-01 02:00:00.5+02"),
            Some(d + 500_000)
        );
        assert_eq!(parse_pg_timestamp("2022-07-01T00:00:00Z"), Some(d));
    }
}
