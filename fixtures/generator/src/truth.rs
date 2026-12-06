//! Ground-truth file describing every injected defect.

use serde::{Deserialize, Serialize};

use crate::generate::{GenStats, MAX_LISTED_IDS, Size, at, end_ts, start_ts};
use crate::timeutil::format_date;

pub const GENERATOR_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DefectKind {
    VocabularyChange,
    NumericScaleShift,
    JsonShapeChange,
    NullRateShift,
    FormatChange,
    WhitespaceChange,
    PartialWrite,
    OrphanRows,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Abrupt,
    Gradual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Defect {
    pub id: String,
    pub kind: DefectKind,
    pub table: String,
    pub columns: Vec<String>,
    /// Ordering axis the boundary lives on.
    pub axis: String,
    /// Boundary start (inclusive), `YYYY-MM-DD` UTC.
    pub from: String,
    /// Boundary end (exclusive). Equal to `from` + 1 day for abrupt changes.
    pub to: String,
    pub shape: Shape,
    pub description: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub details: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fault {
    pub id: String,
    pub defect_ids: Vec<String>,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GroundTruth {
    pub generator_version: u32,
    pub seed: u64,
    pub size: Size,
    pub schema: String,
    pub time_range: [String; 2],
    pub rows: std::collections::BTreeMap<String, u64>,
    pub defects: Vec<Defect>,
    pub faults: Vec<Fault>,
    /// Tables with no injected defects: era detection should find no boundary.
    pub control_tables: Vec<String>,
    /// Foreign keys deliberately left without a supporting index.
    pub fk_without_index: Vec<String>,
    /// Foreign keys added NOT VALID (orphans present).
    pub fk_not_valid: Vec<String>,
    pub notes: Vec<String>,
}

fn abrupt(
    id: &str,
    kind: DefectKind,
    table: &str,
    cols: &[&str],
    axis: &str,
    t: i64,
    desc: &str,
) -> Defect {
    Defect {
        id: id.into(),
        kind,
        table: format!("shop.{table}"),
        columns: cols.iter().map(|s| (*s).to_owned()).collect(),
        axis: axis.into(),
        from: format_date(t),
        to: format_date(t + 86_400),
        shape: Shape::Abrupt,
        description: desc.into(),
        details: serde_json::Value::Null,
    }
}

pub fn build(seed: u64, size: Size, stats: &GenStats) -> GroundTruth {
    let (g_lo, g_hi) = at::country_gradual();
    let (pw_lo, pw_hi) = at::partial_write_window();
    let (o_lo, o_hi) = at::orphan_window();
    let defects = vec![
        abrupt("D1", DefectKind::VocabularyChange, "orders", &["status"], "created_at", at::status_vocab(),
            "status values switch from lower-case {pending,paid,shipped,cancelled} to upper-case, and REFUNDED appears"),
        abrupt("D2", DefectKind::NumericScaleShift, "payments", &["amount"], "created_at", at::cents_to_dollars(),
            "amount switches from integer cents to dollars (x100 scale shift)"),
        abrupt("D3", DefectKind::JsonShapeChange, "events", &["payload"], "created_at", at::json_shape(),
            "payload keys userId/ts/props become user_id/timestamp/properties and key v appears"),
        abrupt("D4", DefectKind::NullRateShift, "customers", &["phone"], "created_at", at::phone_null_shift(),
            "phone null rate rises from ~5% to ~55%"),
        abrupt("D5", DefectKind::FormatChange, "customers", &["phone"], "created_at", at::phone_format(),
            "phone format changes from '(555) 123-4567' to '+1-555-123-4567'"),
        abrupt("D6", DefectKind::WhitespaceChange, "customers", &["email"], "created_at", at::email_whitespace(),
            "about 8% of emails gain a trailing space"),
        abrupt("D7", DefectKind::VocabularyChange, "orders", &["currency"], "created_at", at::cents_to_dollars(),
            "currency codes switch from lower-case to upper-case"),
        abrupt("D8", DefectKind::VocabularyChange, "sessions", &["device"], "id (UUIDv7 time)", at::device_vocab(),
            "device value 'mobile' is replaced by 'ios' and 'android'; table has no timestamp column"),
        Defect {
            id: "D9".into(),
            kind: DefectKind::VocabularyChange,
            table: "shop.customers".into(),
            columns: vec!["country".into()],
            axis: "created_at".into(),
            from: format_date(g_lo),
            to: format_date(g_hi),
            shape: Shape::Gradual,
            description: "country 'US' is gradually replaced by 'USA' (linear mix over six months)".into(),
            details: serde_json::Value::Null,
        },
        Defect {
            id: "D10".into(),
            kind: DefectKind::PartialWrite,
            table: "shop.orders".into(),
            columns: vec![],
            axis: "created_at".into(),
            from: format_date(pw_lo),
            to: format_date(pw_hi),
            shape: Shape::Abrupt,
            description: "about 30% of orders in this window have no order_items rows (every other order has at least one)".into(),
            details: serde_json::json!({
                "affected_orders_total": stats.partial_write_total,
                "affected_order_ids": stats.partial_write_order_ids,
                "ids_listed_cap": MAX_LISTED_IDS,
            }),
        },
        Defect {
            id: "D11".into(),
            kind: DefectKind::OrphanRows,
            table: "shop.order_items".into(),
            columns: vec!["order_id".into()],
            axis: "order of insertion (orders created in window)".into(),
            from: format_date(o_lo),
            to: format_date(o_hi),
            shape: Shape::Abrupt,
            description: "order_items rows reference order ids that do not exist (>= 900000000); FK added NOT VALID".into(),
            details: serde_json::json!({
                "orphan_rows_total": stats.orphan_total,
                "orphan_item_ids": stats.orphan_item_ids,
            }),
        },
    ];
    GroundTruth {
        generator_version: GENERATOR_VERSION,
        seed,
        size,
        schema: "shop".into(),
        time_range: [format_date(start_ts()), format_date(end_ts())],
        rows: stats.rows.clone(),
        defects,
        faults: vec![Fault {
            id: "F1".into(),
            defect_ids: vec!["D2".into(), "D7".into()],
            at: format_date(at::cents_to_dollars()),
        }],
        control_tables: vec!["shop.audit_log".into()],
        fk_without_index: vec!["shop.order_items.order_items_order_id_fkey".into()],
        fk_not_valid: vec!["shop.order_items.order_items_order_id_fkey".into()],
        notes: vec![
            "Synthetic data only. No real people, companies or logs.".into(),
            "payments.id equals orders.id by construction; 5% of orders have no payment.".into(),
        ],
    }
}
