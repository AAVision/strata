//! Classify an error event and compute its fingerprint.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use stratadb_evidence_sources::{EvidenceEvent, Level};

use crate::{fnv1a, template};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// A Python traceback.
    PythonException,
    /// Database connection, SQL or constraint error.
    Database,
    /// A Celery task failure or time limit.
    CeleryTask,
    /// A timeout of any kind.
    Timeout,
    /// An ERROR/FATAL log line without a recognised structure.
    ErrorLog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub category: Category,
    /// Short human title, e.g. `KeyError in charge (payments/tasks.py)`.
    pub title: String,
    pub exception_type: Option<String>,
    /// Top in-app frames (`file:function`), innermost last.
    pub frames: Vec<String>,
    /// Normalized detail (template of the error message).
    pub detail: String,
    pub fingerprint: u64,
}

static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*File "([^"]+)", line \d+, in ([^\s]+)"#).expect("valid regex")
});
static EXC_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([A-Za-z_][\w.]*(?:Error|Exception|Exit|Interrupt|Warning|Timeout|Exceeded|DoesNotExist|NotFound))(?::\s*(.*))?$")
        .expect("valid regex")
});
static LAST_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z_][\w]*(?:\.[A-Za-z_][\w]*)*)(?::\s*(.*))?$").expect("valid regex")
});
static CELERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Task ([\w.]+)\[[0-9a-f-]{36}\] (raised unexpected|retry):?\s*([\w.]+)?")
        .expect("valid regex")
});
static CELERY_LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(SoftTimeLimitExceeded|TimeLimitExceeded)\b").expect("valid regex")
});
static DB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(could not connect to server|connection refused|server closed the connection unexpectedly|",
        r"terminating connection|too many connections|remaining connection slots are reserved|",
        r"canceling statement due to (statement|lock) timeout|deadlock detected|",
        r"duplicate key value violates unique constraint|violates foreign key constraint|violates not-null constraint|",
        r"relation \S+ does not exist|column \S+ does not exist|syntax error at or near|",
        r"OperationalError|IntegrityError|ProgrammingError|InterfaceError|DataError|psycopg2?\.errors\.\w+|SQLSTATE\[?\w+)"
    ))
    .expect("valid regex")
});
static TIMEOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(timed? ?out|timeout|deadline exceeded|504 gateway|ReadTimeout|ConnectTimeout|Task timed out after)\b")
        .expect("valid regex")
});

/// Unambiguous timeout phrases, accepted even when the line has no level.
static STRONG_TIMEOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(timed out|deadline exceeded|504 gateway|ReadTimeout|ConnectTimeout)\b")
        .expect("valid regex")
});

fn short_file(path: &str) -> String {
    let parts: Vec<&str> = path.rsplit(['/', '\\']).take(2).collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}

fn in_app(path: &str) -> bool {
    !(path.contains("site-packages")
        || path.contains("dist-packages")
        || path.contains("/lib/python")
        || path.starts_with('<'))
}

fn finish(
    category: Category,
    title: String,
    exception_type: Option<String>,
    frames: Vec<String>,
    detail: String,
) -> Signature {
    let key = format!(
        "{category:?}|{}|{}|{}",
        exception_type.as_deref().unwrap_or(""),
        frames.join(">"),
        detail
    );
    Signature {
        category,
        title,
        exception_type,
        frames,
        detail,
        fingerprint: fnv1a(key.as_bytes()),
    }
}

/// Classify an event. Returns `None` for events that are not errors.
pub fn classify(ev: &EvidenceEvent) -> Option<Signature> {
    let msg = ev.message.as_str();

    if msg.contains("Traceback (most recent call last)") {
        let frames_all: Vec<(String, String)> = FRAME
            .captures_iter(msg)
            .map(|c| (c[1].to_owned(), c[2].to_owned()))
            .collect();
        let mut app: Vec<String> = frames_all
            .iter()
            .filter(|(f, _)| in_app(f))
            .map(|(f, func)| format!("{}:{func}", short_file(f)))
            .collect();
        if app.is_empty() {
            app = frames_all
                .iter()
                .map(|(f, func)| format!("{}:{func}", short_file(f)))
                .collect();
        }
        let frames: Vec<String> = app.iter().rev().take(3).rev().cloned().collect();
        // The exception line is the last non-indented "dotted.Name[: message]" line;
        // fall back to the last line that looks like a typical exception name.
        let (exc, exc_msg) = msg
            .lines()
            .rev()
            .find_map(|l| {
                if l.starts_with([' ', '\t']) || l.starts_with("Traceback") {
                    return None;
                }
                LAST_LINE.captures(l).map(|c| {
                    (
                        c[1].to_owned(),
                        c.get(2).map(|m| m.as_str().to_owned()).unwrap_or_default(),
                    )
                })
            })
            .or_else(|| {
                EXC_LINE.captures_iter(msg).last().map(|c| {
                    (
                        c[1].to_owned(),
                        c.get(2).map(|m| m.as_str().to_owned()).unwrap_or_default(),
                    )
                })
            })
            .unwrap_or_else(|| ("UnknownException".into(), String::new()));
        let category = if CELERY_LIMIT.is_match(&exc) {
            Category::CeleryTask
        } else if DB.is_match(&exc) || DB.is_match(&exc_msg) {
            Category::Database
        } else if TIMEOUT.is_match(&exc) {
            Category::Timeout
        } else {
            Category::PythonException
        };
        let where_ = frames.last().cloned().unwrap_or_else(|| "?".into());
        let title = format!("{exc} in {where_}");
        // Detail excludes the message text by default for Python exceptions: the
        // same exception at the same place is one incident even if values differ.
        return Some(finish(category, title, Some(exc), frames, String::new()));
    }

    if let Some(c) = CELERY.captures(msg) {
        let task = c[1].to_owned();
        let exc = c.get(3).map(|m| m.as_str().to_owned());
        let title = format!(
            "Celery task {task} {}{}",
            &c[2],
            exc.as_deref().map(|e| format!(": {e}")).unwrap_or_default()
        );
        return Some(finish(
            Category::CeleryTask,
            title,
            exc,
            vec![task],
            String::new(),
        ));
    }
    if let Some(m) = CELERY_LIMIT.find(msg) {
        return Some(finish(
            Category::CeleryTask,
            format!("Celery {}", m.as_str()),
            Some(m.as_str().into()),
            vec![],
            template(msg),
        ));
    }

    let is_error_level = ev.level.is_some_and(Level::is_error);
    if let Some(m) = DB.find(msg) {
        if is_error_level || ev.level.is_none() || ev.level == Some(Level::Warn) {
            let kind = m.as_str().to_owned();
            let detail = template(msg);
            return Some(finish(
                Category::Database,
                format!("Database: {kind}"),
                None,
                vec![],
                detail,
            ));
        }
    }
    let timeout = TIMEOUT.is_match(msg)
        && (is_error_level
            || ev.level == Some(Level::Warn)
            || (ev.level.is_none() && STRONG_TIMEOUT.is_match(msg)));
    if timeout {
        let detail = template(msg);
        return Some(finish(
            Category::Timeout,
            format!("Timeout: {}", truncate(&detail, 80)),
            None,
            vec![],
            detail,
        ));
    }
    if is_error_level {
        let detail = template(msg);
        return Some(finish(
            Category::ErrorLog,
            truncate(&detail, 100),
            None,
            vec![],
            detail,
        ));
    }
    None
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(n).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use stratadb_evidence_sources::{RawRef, TsProvenance};

    use super::*;

    pub(crate) fn ev(msg: &str) -> EvidenceEvent {
        EvidenceEvent {
            source_id: "s".into(),
            event_id: "e".into(),
            timestamp_ms: 0,
            ts_provenance: TsProvenance::SourceTimestamp,
            ingestion_ms: None,
            level: stratadb_evidence_sources::parse::parse_line(msg).level,
            message: msg.into(),
            truncated: false,
            fields: None,
            stream: "st".into(),
            group: "g".into(),
            raw_ref: RawRef::File {
                path: "x".into(),
                byte_offset: 0,
                byte_len: 0,
            },
            ids: vec![],
            joined: 1,
        }
    }

    const TB1: &str = "Traceback (most recent call last):\n  File \"/usr/lib/python3.12/site-packages/django/core/handlers/base.py\", line 197, in _get_response\n    response = wrapped_callback(request)\n  File \"/app/payments/views.py\", line 41, in charge\n    amount = order['amount']\nKeyError: 'amount'";

    #[test]
    fn python_traceback_uses_app_frames_and_type() {
        let s = classify(&ev(TB1)).expect("error");
        assert_eq!(s.category, Category::PythonException);
        assert_eq!(s.exception_type.as_deref(), Some("KeyError"));
        assert_eq!(s.frames, vec!["payments/views.py:charge"]);
        assert_eq!(s.title, "KeyError in payments/views.py:charge");
    }

    #[test]
    fn same_exception_same_place_different_values_is_one_fingerprint() {
        let a = classify(&ev(TB1)).expect("a");
        let b = classify(&ev(&TB1
            .replace("41", "44")
            .replace("'amount'", "'currency'")))
        .expect("b");
        assert_eq!(a.fingerprint, b.fingerprint);
        let c = classify(&ev(&TB1.replace("KeyError", "ValueError"))).expect("c");
        assert_ne!(a.fingerprint, c.fingerprint);
    }

    #[test]
    fn database_errors() {
        let s = classify(&ev(
            "ERROR django.db: OperationalError: could not connect to server: Connection refused",
        ))
        .expect("db");
        assert_eq!(s.category, Category::Database);
        let tb = "Traceback (most recent call last):\n  File \"/app/x.py\", line 1, in f\n    q()\npsycopg2.errors.UniqueViolation: duplicate key value violates unique constraint \"orders_pkey\"";
        assert_eq!(
            classify(&ev(tb)).expect("db tb").category,
            Category::Database
        );
    }

    #[test]
    fn celery_and_timeouts() {
        let s = classify(&ev("ERROR Task shop.tasks.charge[0f8fad5b-d9cb-469f-a165-70867728950e] raised unexpected: KeyError('x')")).expect("celery");
        assert_eq!(s.category, Category::CeleryTask);
        assert_eq!(s.frames, vec!["shop.tasks.charge"]);
        let t = classify(&ev(
            "2024-05-01T00:00:00Z abc Task timed out after 30.03 seconds",
        ))
        .expect("timeout");
        assert_eq!(t.category, Category::Timeout);
    }

    #[test]
    fn info_lines_are_not_incidents() {
        assert!(classify(&ev("INFO request completed in 35ms")).is_none());
        assert!(classify(&ev("just text")).is_none());
    }

    #[test]
    fn generic_errors_group_by_template() {
        let a = classify(&ev("ERROR failed to charge order 1234")).expect("a");
        let b = classify(&ev("ERROR failed to charge order 98")).expect("b");
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.category, Category::ErrorLog);
    }
}
