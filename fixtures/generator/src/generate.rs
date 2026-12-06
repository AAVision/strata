//! Deterministic row generation with injected, documented defects.
//!
//! Every table is produced by an independent stream. Cross-table consistency
//! (an order's time, its items, its payment) comes from per-entity RNGs derived
//! from `(seed, table tag, id)`, so no stream needs to hold another in memory.

use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::copy::push_field;
use crate::timeutil::{format_ts, ts};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    /// ~250k rows, tens of MB. Tests and demo.
    Xs,
    /// ~10M rows, a few GB. Phase 2+ benchmarks.
    S,
    /// ~100M rows, tens of GB. Only if you decide to.
    M,
}

impl Size {
    pub fn multiplier(self) -> u64 {
        match self {
            Size::Xs => 1,
            Size::S => 40,
            Size::M => 400,
        }
    }
}

/// Time range covered by the data.
pub fn start_ts() -> i64 {
    ts(2019, 1, 1)
}
pub fn end_ts() -> i64 {
    ts(2026, 1, 1)
}

/// Defect boundary dates (also written to ground truth).
pub mod at {
    use crate::timeutil::ts;
    pub fn phone_null_shift() -> i64 {
        ts(2020, 9, 1)
    }
    pub fn orphan_window() -> (i64, i64) {
        (ts(2020, 5, 1), ts(2020, 5, 8))
    }
    pub fn status_vocab() -> i64 {
        ts(2021, 3, 15)
    }
    pub fn email_whitespace() -> i64 {
        ts(2021, 6, 1)
    }
    pub fn phone_format() -> i64 {
        ts(2022, 1, 10)
    }
    pub fn device_vocab() -> i64 {
        ts(2022, 4, 1)
    }
    pub fn cents_to_dollars() -> i64 {
        ts(2022, 7, 1)
    }
    pub fn json_shape() -> i64 {
        ts(2023, 2, 1)
    }
    pub fn partial_write_window() -> (i64, i64) {
        (ts(2023, 10, 1), ts(2023, 10, 15))
    }
    pub fn country_gradual() -> (i64, i64) {
        (ts(2024, 1, 1), ts(2024, 7, 1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub customers: u64,
    pub orders: u64,
    pub events: u64,
    pub audit_log: u64,
    pub sessions: u64,
}

impl Counts {
    pub fn for_size(size: Size) -> Self {
        let m = size.multiplier();
        Self {
            customers: 10_000 * m,
            orders: 40_000 * m,
            events: 30_000 * m,
            audit_log: 10_000 * m,
            sessions: 10_000 * m,
        }
    }
}

const TAG_CUSTOMER: u64 = 1;
const TAG_ORDER: u64 = 2;
const TAG_ITEMS: u64 = 3;
const TAG_PAYMENT: u64 = 4;
const TAG_EVENT: u64 = 5;
const TAG_AUDIT: u64 = 6;
const TAG_SESSION: u64 = 7;

fn mix(seed: u64, tag: u64, id: u64) -> u64 {
    // SplitMix64-style mixing: stable across platforms.
    let mut z =
        seed ^ tag.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ id.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn entity_rng(seed: u64, tag: u64, id: u64) -> ChaCha8Rng {
    ChaCha8Rng::seed_from_u64(mix(seed, tag, id))
}

/// Monotonic-ish timestamp for the `id`-th of `n` entities (1-based), with
/// jitter smaller than one step so order is preserved.
pub fn time_for(seed: u64, tag: u64, id: u64, n: u64) -> i64 {
    let span = (end_ts() - start_ts()) as i128;
    let step = (span / i128::from(n.max(1))).max(1);
    let base = start_ts() as i128 + i128::from(id.saturating_sub(1)) * span / i128::from(n.max(1));
    let jitter = (mix(seed, tag ^ 0xABCD, id) as i128).rem_euclid(step);
    (base + jitter) as i64
}

/// Which entity (by id) was the last created at or before `t`.
fn last_id_before(t: i64, n: u64) -> u64 {
    let span = (end_ts() - start_ts()) as i128;
    let k = ((t - start_ts()) as i128 * i128::from(n) / span) as i64;
    k.clamp(1, n as i64) as u64
}

pub const ORPHAN_ORDER_ID_BASE: u64 = 900_000_000;

/// `created_at` of customer `id` (same value the customers stream writes).
pub fn customer_created_at(seed: u64, counts: &Counts, id: u64) -> i64 {
    time_for(seed, TAG_CUSTOMER, id, counts.customers)
}

/// Per-order facts shared by the orders, order_items and payments streams.
#[derive(Debug, Clone)]
pub struct OrderFacts {
    pub id: u64,
    pub created_at: i64,
    pub customer_id: u64,
    pub n_items: u32,
    /// Item count was forced to 0 (partial write defect).
    pub partial_write: bool,
    pub has_payment: bool,
    pub total_cents: u64,
    pub orphan_extra: bool,
}

pub fn order_facts(seed: u64, counts: &Counts, id: u64) -> OrderFacts {
    let created_at = time_for(seed, TAG_ORDER, id, counts.orders);
    let mut r = entity_rng(seed, TAG_ORDER, id);
    let customer_id = r.random_range(1..=last_id_before(created_at, counts.customers));
    let mut n_items = r.random_range(1..=4u32);
    let (pw_lo, pw_hi) = at::partial_write_window();
    let partial_write = created_at >= pw_lo && created_at < pw_hi && r.random_bool(0.30);
    if partial_write {
        n_items = 0;
    }
    let has_payment = r.random_bool(0.95);
    let total_cents = r.random_range(500..=50_000u64);
    let (o_lo, o_hi) = at::orphan_window();
    let orphan_extra = created_at >= o_lo && created_at < o_hi && r.random_bool(0.20);
    OrderFacts {
        id,
        created_at,
        customer_id,
        n_items,
        partial_write,
        has_payment,
        total_cents,
        orphan_extra,
    }
}

/// Table definitions in load order.
pub const TABLES: [(&str, &[&str]); 7] = [
    (
        "customers",
        &[
            "id",
            "created_at",
            "email",
            "phone",
            "country",
            "marketing_opt_in",
        ],
    ),
    (
        "orders",
        &[
            "id",
            "customer_id",
            "created_at",
            "status",
            "total",
            "currency",
            "metadata",
        ],
    ),
    (
        "order_items",
        &["id", "order_id", "sku", "quantity", "unit_price"],
    ),
    (
        "payments",
        &[
            "id",
            "order_id",
            "created_at",
            "amount",
            "method",
            "provider_ref",
        ],
    ),
    ("events", &["id", "created_at", "kind", "payload"]),
    (
        "audit_log",
        &["id", "created_at", "actor", "action", "details"],
    ),
    ("sessions", &["id", "user_agent", "device"]),
];

/// Statistics collected while generating; used for the ground-truth file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenStats {
    pub rows: std::collections::BTreeMap<String, u64>,
    pub partial_write_order_ids: Vec<u64>,
    pub partial_write_total: u64,
    pub orphan_item_ids: Vec<u64>,
    pub orphan_total: u64,
}

/// Cap on identifier lists kept in ground truth (counts are always exact).
pub const MAX_LISTED_IDS: usize = 10_000;

/// A streaming generator for one table.
#[derive(Debug)]
pub struct TableStream {
    pub table: &'static str,
    seed: u64,
    counts: Counts,
    cursor: u64,
    next_item_id: u64,
    next_orphan: u64,
    done: bool,
}

impl TableStream {
    pub fn new(table: &'static str, seed: u64, counts: Counts) -> Self {
        Self {
            table,
            seed,
            counts,
            cursor: 1,
            next_item_id: 1,
            next_orphan: 0,
            done: false,
        }
    }

    /// Append up to `max_rows` COPY lines (each ending in `\n`) to `buf`.
    /// Returns the number of rows appended; 0 means the stream is finished.
    pub fn next_batch(&mut self, buf: &mut String, max_rows: usize, stats: &mut GenStats) -> usize {
        if self.done {
            return 0;
        }
        let mut produced = 0;
        let mut line = String::with_capacity(256);
        while produced < max_rows {
            let more = match self.table {
                "customers" => self.customer(&mut line),
                "orders" => self.order(&mut line),
                "order_items" => self.items(&mut line, stats),
                "payments" => self.payment(&mut line),
                "events" => self.event(&mut line),
                "audit_log" => self.audit(&mut line),
                "sessions" => self.session(&mut line),
                _ => false,
            };
            if !line.is_empty() {
                // order_items can emit several lines at once, already newline-separated.
                buf.push_str(&line);
                if !line.ends_with('\n') {
                    buf.push('\n');
                }
                produced += line.matches('\n').count().max(1);
                line.clear();
            }
            if !more {
                self.done = true;
                break;
            }
        }
        *stats.rows.entry(self.table.to_owned()).or_default() += produced as u64;
        produced
    }

    fn customer(&mut self, line: &mut String) -> bool {
        let n = self.counts.customers;
        if self.cursor > n {
            return false;
        }
        let id = self.cursor;
        self.cursor += 1;
        let t = time_for(self.seed, TAG_CUSTOMER, id, n);
        let mut r = entity_rng(self.seed, TAG_CUSTOMER, id);
        let tld = ["com", "org", "net"][r.random_range(0..3usize)];
        let mut email = format!("user{id}@example.{tld}");
        if t >= at::email_whitespace() && r.random_bool(0.08) {
            email.push(' ');
        }
        let null_rate = if t >= at::phone_null_shift() {
            0.55
        } else {
            0.05
        };
        let phone = if r.random_bool(null_rate) {
            None
        } else {
            let (a, b, c) = (
                r.random_range(200..999u32),
                r.random_range(200..999u32),
                r.random_range(0..10_000u32),
            );
            Some(if t >= at::phone_format() {
                format!("+1-{a:03}-{b:03}-{c:04}")
            } else {
                format!("({a:03}) {b:03}-{c:04}")
            })
        };
        let base_country = ["US", "US", "US", "CA", "GB", "DE", "FR"][r.random_range(0..7usize)];
        let (g_lo, g_hi) = at::country_gradual();
        let usa_p = if t < g_lo {
            0.0
        } else if t >= g_hi {
            1.0
        } else {
            (t - g_lo) as f64 / (g_hi - g_lo) as f64
        };
        let country = if base_country == "US" && r.random_bool(usa_p) {
            "USA"
        } else {
            base_country
        };
        let opt_in = if r.random_bool(0.3) { "t" } else { "f" };
        push_field(line, Some(&id.to_string()));
        push_field(line, Some(&format_ts(t)));
        push_field(line, Some(&email));
        push_field(line, phone.as_deref());
        push_field(line, Some(country));
        push_field(line, Some(opt_in));
        true
    }

    fn order(&mut self, line: &mut String) -> bool {
        if self.cursor > self.counts.orders {
            return false;
        }
        let f = order_facts(self.seed, &self.counts, self.cursor);
        self.cursor += 1;
        let mut r = entity_rng(self.seed, TAG_ORDER ^ 0xF00D, f.id);
        let lower = [
            "pending",
            "paid",
            "paid",
            "shipped",
            "shipped",
            "shipped",
            "cancelled",
        ];
        let upper = [
            "PENDING",
            "PAID",
            "PAID",
            "SHIPPED",
            "SHIPPED",
            "SHIPPED",
            "CANCELLED",
            "REFUNDED",
        ];
        let status = if f.created_at >= at::status_vocab() {
            upper[r.random_range(0..upper.len())]
        } else {
            lower[r.random_range(0..lower.len())]
        };
        let cur = ["usd", "usd", "eur", "gbp"][r.random_range(0..4usize)];
        let currency = if f.created_at >= at::cents_to_dollars() {
            cur.to_uppercase()
        } else {
            cur.to_owned()
        };
        let channel = ["web", "web", "app", "phone"][r.random_range(0..4usize)];
        let coupon = if r.random_bool(0.1) {
            format!("\"SAVE{}\"", r.random_range(5..30u32))
        } else {
            "null".into()
        };
        let metadata = format!("{{\"channel\": \"{channel}\", \"coupon\": {coupon}}}");
        push_field(line, Some(&f.id.to_string()));
        push_field(line, Some(&f.customer_id.to_string()));
        push_field(line, Some(&format_ts(f.created_at)));
        push_field(line, Some(status));
        push_field(
            line,
            Some(&format!(
                "{}.{:02}",
                f.total_cents / 100,
                f.total_cents % 100
            )),
        );
        push_field(line, Some(&currency));
        push_field(line, Some(&metadata));
        true
    }

    fn items(&mut self, out: &mut String, stats: &mut GenStats) -> bool {
        if self.cursor > self.counts.orders {
            return false;
        }
        let f = order_facts(self.seed, &self.counts, self.cursor);
        self.cursor += 1;
        if f.partial_write {
            stats.partial_write_total += 1;
            if stats.partial_write_order_ids.len() < MAX_LISTED_IDS {
                stats.partial_write_order_ids.push(f.id);
            }
        }
        let mut r = entity_rng(self.seed, TAG_ITEMS, f.id);
        let mut line = String::with_capacity(96);
        let mut emit = |order_id: u64, r: &mut ChaCha8Rng, out: &mut String, item_id: u64| {
            line.clear();
            let sku = format!("SKU-{:05}", r.random_range(1..5000u32));
            let qty = r.random_range(1..=5u32);
            let price = r.random_range(199..=19_999u32);
            push_field(&mut line, Some(&item_id.to_string()));
            push_field(&mut line, Some(&order_id.to_string()));
            push_field(&mut line, Some(&sku));
            push_field(&mut line, Some(&qty.to_string()));
            push_field(
                &mut line,
                Some(&format!("{}.{:02}", price / 100, price % 100)),
            );
            out.push_str(&line);
            out.push('\n');
        };
        for _ in 0..f.n_items {
            emit(f.id, &mut r, out, self.next_item_id);
            self.next_item_id += 1;
        }
        if f.orphan_extra {
            let orphan_order = ORPHAN_ORDER_ID_BASE + self.next_orphan;
            self.next_orphan += 1;
            stats.orphan_total += 1;
            if stats.orphan_item_ids.len() < MAX_LISTED_IDS {
                stats.orphan_item_ids.push(self.next_item_id);
            }
            emit(orphan_order, &mut r, out, self.next_item_id);
            self.next_item_id += 1;
        }
        true
    }

    fn payment(&mut self, line: &mut String) -> bool {
        loop {
            if self.cursor > self.counts.orders {
                return false;
            }
            let f = order_facts(self.seed, &self.counts, self.cursor);
            self.cursor += 1;
            if !f.has_payment {
                continue;
            }
            let mut r = entity_rng(self.seed, TAG_PAYMENT, f.id);
            let t = f.created_at + r.random_range(0..3600i64);
            let amount = if f.created_at >= at::cents_to_dollars() {
                format!("{}.{:02}", f.total_cents / 100, f.total_cents % 100)
            } else {
                format!("{}.00", f.total_cents) // the legacy era stored cents in the same column
            };
            let method =
                ["card", "card", "card", "paypal", "bank_transfer"][r.random_range(0..5usize)];
            let provider_ref = format!(
                "ch_{:024x}",
                u128::from(r.random::<u64>()) << 32 | u128::from(r.random::<u32>())
            );
            push_field(line, Some(&f.id.to_string())); // payment id = order id (1:1, simple)
            push_field(line, Some(&f.id.to_string()));
            push_field(line, Some(&format_ts(t)));
            push_field(line, Some(&amount));
            push_field(line, Some(method));
            push_field(line, Some(&provider_ref));
            return true;
        }
    }

    fn event(&mut self, line: &mut String) -> bool {
        let n = self.counts.events;
        if self.cursor > n {
            return false;
        }
        let id = self.cursor;
        self.cursor += 1;
        let t = time_for(self.seed, TAG_EVENT, id, n);
        let mut r = entity_rng(self.seed, TAG_EVENT, id);
        let kind = [
            "page_view",
            "page_view",
            "page_view",
            "click",
            "click",
            "signup",
            "purchase",
        ][r.random_range(0..7usize)];
        let user = r.random_range(1..=last_id_before(t, self.counts.customers));
        let page = ["/", "/cart", "/checkout", "/product"][r.random_range(0..4usize)];
        let payload = if t >= at::json_shape() {
            format!(
                "{{\"user_id\": {user}, \"timestamp\": {t}, \"properties\": {{\"page\": \"{page}\"}}, \"v\": 2}}"
            )
        } else {
            format!("{{\"userId\": {user}, \"ts\": {t}, \"props\": {{\"page\": \"{page}\"}}}}")
        };
        push_field(line, Some(&id.to_string()));
        push_field(line, Some(&format_ts(t)));
        push_field(line, Some(kind));
        push_field(line, Some(&payload));
        true
    }

    fn audit(&mut self, line: &mut String) -> bool {
        let n = self.counts.audit_log;
        if self.cursor > n {
            return false;
        }
        let id = self.cursor;
        self.cursor += 1;
        let t = time_for(self.seed, TAG_AUDIT, id, n);
        let mut r = entity_rng(self.seed, TAG_AUDIT, id);
        let actor = ["system", "system", "admin", "user"][r.random_range(0..4usize)];
        let action = [
            "login",
            "logout",
            "update_profile",
            "export",
            "settings_change",
        ][r.random_range(0..5usize)];
        let ip_class = if r.random_bool(0.7) {
            "internal"
        } else {
            "external"
        };
        push_field(line, Some(&id.to_string()));
        push_field(line, Some(&format_ts(t)));
        push_field(line, Some(actor));
        push_field(line, Some(action));
        push_field(line, Some(&format!("{{\"ip_class\": \"{ip_class}\"}}")));
        true
    }

    fn session(&mut self, line: &mut String) -> bool {
        let n = self.counts.sessions;
        if self.cursor > n {
            return false;
        }
        let id = self.cursor;
        self.cursor += 1;
        let t = time_for(self.seed, TAG_SESSION, id, n);
        let mut r = entity_rng(self.seed, TAG_SESSION, id);
        let device = if t >= at::device_vocab() {
            ["ios", "android", "android", "desktop", "desktop", "tablet"][r.random_range(0..6usize)]
        } else {
            ["mobile", "mobile", "desktop", "desktop", "tablet"][r.random_range(0..5usize)]
        };
        let ua = ["Mozilla/5.0", "curl/8.0", "okhttp/4.12"][r.random_range(0..3usize)];
        push_field(
            line,
            Some(&uuid_v7(t * 1000 + r.random_range(0..1000i64), &mut r)),
        );
        push_field(line, Some(ua));
        push_field(line, Some(device));
        true
    }
}

/// RFC 9562 UUIDv7: 48-bit Unix ms, version 7, variant 10, random rest.
pub fn uuid_v7(unix_ms: i64, r: &mut ChaCha8Rng) -> String {
    let ms = (unix_ms as u64) & 0xFFFF_FFFF_FFFF;
    let rand_a: u16 = r.random::<u16>() & 0x0FFF;
    let rand_b: u64 = r.random::<u64>() & 0x3FFF_FFFF_FFFF_FFFF;
    let hi: u64 = (ms << 16) | 0x7000 | u64::from(rand_a);
    let lo: u64 = 0x8000_0000_0000_0000 | rand_b;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xFFFF,
        hi & 0xFFFF,
        lo >> 48,
        lo & 0xFFFF_FFFF_FFFF
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeutil::ts;

    fn all_rows(table: &'static str, seed: u64) -> (Vec<Vec<String>>, GenStats) {
        let mut s = TableStream::new(table, seed, Counts::for_size(Size::Xs));
        let mut stats = GenStats::default();
        let mut buf = String::new();
        while s.next_batch(&mut buf, 5000, &mut stats) > 0 {}
        let rows = buf
            .lines()
            .map(|l| l.split('\t').map(str::to_owned).collect())
            .collect();
        (rows, stats)
    }

    fn parse_ts(s: &str) -> i64 {
        let y: i64 = s[0..4].parse().expect("y");
        let m: u32 = s[5..7].parse().expect("m");
        let d: u32 = s[8..10].parse().expect("d");
        let hh: i64 = s[11..13].parse().expect("h");
        let mm: i64 = s[14..16].parse().expect("min");
        let ss: i64 = s[17..19].parse().expect("s");
        ts(y, m, d) + hh * 3600 + mm * 60 + ss
    }

    #[test]
    fn deterministic_for_a_seed() {
        let (a, _) = all_rows("orders", 42);
        let (b, _) = all_rows("orders", 42);
        let (c, _) = all_rows("orders", 43);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn row_counts_and_columns() {
        for (table, cols) in TABLES {
            let (rows, stats) = all_rows(table, 7);
            assert!(!rows.is_empty(), "{table}");
            assert_eq!(stats.rows[table], rows.len() as u64, "{table}");
            for r in &rows {
                assert_eq!(r.len(), cols.len(), "{table}: {r:?}");
            }
        }
    }

    #[test]
    fn timestamps_are_monotonic_and_in_range() {
        let (rows, _) = all_rows("orders", 1);
        let times: Vec<i64> = rows.iter().map(|r| parse_ts(&r[2])).collect();
        assert!(times.windows(2).all(|w| w[0] <= w[1]));
        assert!(times[0] >= start_ts() && *times.last().expect("last") < end_ts());
    }

    #[test]
    fn status_vocabulary_switches_at_boundary() {
        let (rows, _) = all_rows("orders", 1);
        for r in rows {
            let t = parse_ts(&r[2]);
            let st = &r[3];
            if t < at::status_vocab() {
                assert_eq!(st, &st.to_lowercase());
            } else {
                assert_eq!(st, &st.to_uppercase());
            }
        }
    }

    #[test]
    fn cents_to_dollars_shift_is_about_100x() {
        let (rows, _) = all_rows("payments", 3);
        let mean = |pred: &dyn Fn(i64) -> bool| {
            let v: Vec<f64> = rows
                .iter()
                .filter(|r| pred(parse_ts(&r[2])))
                .map(|r| r[3].parse::<f64>().expect("num"))
                .collect();
            v.iter().sum::<f64>() / v.len() as f64
        };
        let b = at::cents_to_dollars();
        let ratio = mean(&|t| t < b - 86_400) / mean(&|t| t > b + 86_400);
        assert!((80.0..120.0).contains(&ratio), "ratio {ratio}");
    }

    #[test]
    fn json_keys_change() {
        let (rows, _) = all_rows("events", 5);
        for r in rows {
            let t = parse_ts(&r[1]);
            let v: serde_json::Value = serde_json::from_str(&r[3]).expect("json");
            if t < at::json_shape() {
                assert!(v.get("userId").is_some() && v.get("user_id").is_none());
            } else {
                assert!(v.get("user_id").is_some() && v.get("v").is_some());
            }
        }
    }

    #[test]
    fn phone_null_rate_shifts() {
        let (rows, _) = all_rows("customers", 9);
        let rate = |lo: i64, hi: i64| {
            let sel: Vec<_> = rows
                .iter()
                .filter(|r| {
                    let t = parse_ts(&r[1]);
                    t >= lo && t < hi
                })
                .collect();
            sel.iter().filter(|r| r[3] == "\\N").count() as f64 / sel.len() as f64
        };
        let b = at::phone_null_shift();
        let before = rate(start_ts(), b);
        let after = rate(b, end_ts());
        assert!(before < 0.10, "{before}");
        assert!(after > 0.45, "{after}");
    }

    #[test]
    fn partial_writes_and_orphans_are_recorded() {
        let (rows, stats) = all_rows("order_items", 11);
        assert!(stats.partial_write_total > 0);
        assert!(stats.orphan_total > 0);
        let order_ids: std::collections::HashSet<u64> =
            rows.iter().map(|r| r[1].parse().expect("id")).collect();
        for id in &stats.partial_write_order_ids {
            assert!(
                !order_ids.contains(id),
                "partial-write order {id} must have no items"
            );
        }
        let orphans = rows
            .iter()
            .filter(|r| r[1].parse::<u64>().expect("id") >= ORPHAN_ORDER_ID_BASE)
            .count();
        assert_eq!(orphans as u64, stats.orphan_total);
    }

    #[test]
    fn uuid_v7_encodes_time_and_version() {
        let mut r = ChaCha8Rng::seed_from_u64(1);
        let ms = 1_700_000_000_123i64;
        let u = uuid_v7(ms, &mut r);
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "7");
        assert!(matches!(&u[19..20], "8" | "9" | "a" | "b"));
        let hex: String = u.replace('-', "")[..12].to_owned();
        assert_eq!(i64::from_str_radix(&hex, 16).expect("hex"), ms);
    }
}
