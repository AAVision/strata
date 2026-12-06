//! Synthetic application logs that reference fixture rows, with per-line ground
//! truth, for evaluating evidence ↔ row correlation (roadmap Phase 5e).
//!
//! Lines mimic a Django web tier (JSON) and a Celery worker (plain text).
//! About 3% of order references point at ids that do not exist in the fixture.

use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::generate::{Counts, Size, order_facts};
use crate::timeutil::format_ts;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ref {
    /// `shop.orders`, `shop.customers`
    pub table: String,
    pub key: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LineTruth {
    /// 1-based line number in the log file.
    pub line: u64,
    pub refs: Vec<Ref>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogsTruth {
    pub seed: u64,
    pub size: Size,
    pub lines: u64,
    pub per_line: Vec<LineTruth>,
    pub notes: Vec<String>,
}

fn iso_ms(unix_s: i64, ms: u32) -> String {
    let base = format_ts(unix_s); // "YYYY-MM-DD HH:MM:SS+00"
    format!("{}T{}.{ms:03}Z", &base[..10], &base[11..19])
}

/// Generate `n_lines` log lines (newline-terminated) and their truth.
pub fn generate(seed: u64, size: Size, n_lines: u64) -> (String, LogsTruth) {
    let counts = Counts::for_size(size);
    let mut r = ChaCha8Rng::seed_from_u64(seed ^ 0x005E_ED0F_1065);
    let mut out = String::with_capacity((n_lines * 160) as usize);
    let mut per_line = Vec::with_capacity(n_lines as usize);
    let step = (counts.orders / n_lines.max(1)).max(1);
    for i in 0..n_lines {
        // Walk orders in id (= time) order so the file is mostly chronological.
        let real_id = (1 + i * step + r.random_range(0..step)).min(counts.orders);
        let f = order_facts(seed, &counts, real_id);
        let missing = r.random_bool(0.03);
        let order_id = if missing {
            counts.orders + 1000 + r.random_range(0..50_000u64)
        } else {
            real_id
        };
        let t = f.created_at + r.random_range(0..120i64);
        let ms = r.random_range(0..1000u32);
        let req: String = (0..12)
            .map(|_| char::from(b"0123456789abcdef"[r.random_range(0..16usize)]))
            .collect();
        let mut refs = vec![Ref {
            table: "shop.orders".into(),
            key: order_id.to_string(),
            exists: !missing,
        }];
        let line = match r.random_range(0..10u32) {
            // Web JSON with customer and order ids; numbers that are not ids nearby.
            0..=5 => {
                refs.push(Ref {
                    table: "shop.customers".into(),
                    key: f.customer_id.to_string(),
                    exists: true,
                });
                serde_json::json!({
                    "timestamp": iso_ms(t, ms),
                    "level": if r.random_bool(0.05) { "ERROR" } else { "INFO" },
                    "logger": "shop.http",
                    "message": format!("POST /api/orders/{order_id}/pay 200 in {}ms", 5 + r.random_range(0..900u32)),
                    "request_id": req,
                    "order_id": order_id,
                    "customer_id": f.customer_id,
                    "status": 200,
                    "item_count": r.random_range(1..5u32),
                })
                .to_string()
            }
            // Worker plain text, ids as key=value.
            6..=8 => format!(
                "{} INFO celery.app.trace: Task shop.tasks.charge[{req}] succeeded in 0.{:03}s: None order_id={order_id} attempt=1",
                iso_ms(t, ms),
                r.random_range(1..999u32)
            ),
            // A line with no entity id at all (a health check).
            _ => {
                refs.clear();
                format!(
                    "{} INFO shop.health: ok db=up queue=12 took={}ms",
                    iso_ms(t, ms),
                    r.random_range(1..50u32)
                )
            }
        };
        out.push_str(&line);
        out.push('\n');
        per_line.push(LineTruth { line: i + 1, refs });
    }
    (
        out,
        LogsTruth {
            seed,
            size,
            lines: n_lines,
            per_line,
            notes: vec![
                "Synthetic logs. order_id values >= orders + 1000 do not exist in the fixture."
                    .into(),
                "Numbers such as status, item_count, attempt, queue and took are not row ids."
                    .into(),
            ],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_labelled() {
        let (a, ta) = generate(42, Size::Xs, 500);
        let (b, _) = generate(42, Size::Xs, 500);
        assert_eq!(a, b);
        assert_eq!(a.lines().count(), 500);
        let missing = ta
            .per_line
            .iter()
            .flat_map(|l| &l.refs)
            .filter(|r| !r.exists)
            .count();
        assert!((5..=30).contains(&missing), "{missing}");
    }
}
