//! Correlation: which log or trace records reference which database rows
//! (roadmap Phase 5e). Read-only and explicit about its assumptions.
//!
//! 1. **Mapping** entity ids (`order_id`) to tables (`shop.orders`) by name,
//!    only for tables with a single-column primary key. Mappings are
//!    INFERRED; the user can confirm or override them.
//! 2. **Candidates**: every extracted entity id whose value fits the key type.
//! 3. **Verification**: one batched primary-key lookup per table
//!    (`pk = ANY($1)`), through [`RowLookup`].
//! 4. **Links**: the id matched an existing row (INFERRED: the mapping is a
//!    guess even when the value matches). References to absent rows are
//!    reported separately. Weak ids (integers under 6 digits) carry the
//!    `WEAK_ID` caveat; events earlier than the row's creation (more than
//!    one hour) are flagged.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use strata_core::{Claim, ClaimBuilder, ClaimKind, Confidence, Evidence, LimitCode, Subject};
use strata_evidence_sources::ids::{entity_from_key, snake};
use strata_evidence_sources::{EvidenceEvent, IdKind};
use strata_profiler::schema::{CatalogSnapshot, Table};

pub mod pg;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyType {
    Integer,
    Uuid,
    Text,
}

impl KeyType {
    pub fn from_pg(t: &str) -> KeyType {
        match t.to_ascii_lowercase().as_str() {
            "bigint" | "integer" | "smallint" => KeyType::Integer,
            "uuid" => KeyType::Uuid,
            _ => KeyType::Text,
        }
    }

    pub fn fits(self, v: &str) -> bool {
        match self {
            KeyType::Integer => {
                !v.is_empty() && v.len() <= 19 && v.bytes().all(|b| b.is_ascii_digit())
            }
            KeyType::Uuid => {
                v.len() == 36
                    && v.chars().enumerate().all(|(i, c)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            c == '-'
                        } else {
                            c.is_ascii_hexdigit()
                        }
                    })
            }
            KeyType::Text => !v.is_empty() && v.len() <= 256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityMap {
    /// Entity name as extracted (`order` from `order_id`).
    pub entity: String,
    /// `schema.table`
    pub table: String,
    pub column: String,
    pub data_type: String,
    pub key_type: KeyType,
    /// `name` (inferred from table/entity names) or `user`.
    pub how: String,
}

fn plural_forms(e: &str) -> Vec<String> {
    let mut v = vec![format!("{e}s"), e.to_owned(), format!("{e}es")];
    if let Some(stem) = e.strip_suffix('y') {
        v.push(format!("{stem}ies"));
    }
    for (one, many) in [
        ("person", "people"),
        ("child", "children"),
        ("status", "statuses"),
    ] {
        if e == one || e.ends_with(&format!("_{one}")) {
            v.push(format!("{}{many}", &e[..e.len() - one.len()]));
        }
    }
    v
}

/// Table name as an entity would spell it: snake_case, without `tbl_`-style prefixes.
fn table_forms(name: &str) -> Vec<String> {
    let n = snake(name);
    let mut v = vec![n.clone()];
    for p in ["tbl_", "tb_", "t_", "app_"] {
        if let Some(rest) = n.strip_prefix(p) {
            v.push(rest.to_owned());
        }
    }
    v
}

fn name_matches(entity: &str, table: &Table) -> bool {
    let forms = plural_forms(entity);
    table_forms(&table.name).iter().any(|t| forms.contains(t))
}

fn col_type<'a>(t: &'a Table, col: &str) -> &'a str {
    t.columns
        .iter()
        .find(|c| c.name == col)
        .map_or("", |c| c.data_type.as_str())
}

/// Columns logs may use to name a row of `t`: the single-column primary key
/// (or `prefer` when an FK points at another unique column), then unique
/// single-column UUID or public-id style columns (`uuid`, `public_id`,
/// `external_id`, `*_number`, `code`, `slug`), so `order_id=<uuid>` still
/// links when the primary key is a bigint.
fn key_columns(t: &Table, prefer: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = prefer {
        out.push(p.to_owned());
    }
    if t.primary_key.len() == 1 && !out.contains(&t.primary_key[0]) {
        out.push(t.primary_key[0].clone());
    }
    let unique_cols = t
        .indexes
        .iter()
        .filter(|i| i.unique && i.valid && !i.partial && i.key_columns.len() == 1)
        .map(|i| i.key_columns[0].clone());
    for c in unique_cols {
        if out.contains(&c) {
            continue;
        }
        let ty = col_type(t, &c).to_ascii_lowercase();
        let lc = c.to_ascii_lowercase();
        let publicish = [
            "uuid",
            "public_id",
            "external_id",
            "ext_id",
            "guid",
            "number",
            "code",
            "slug",
            "reference",
            "ref",
        ]
        .iter()
        .any(|k| lc == *k || lc.ends_with(&format!("_{k}")));
        if out.is_empty() || ty == "uuid" || publicish {
            out.push(c);
        }
    }
    out
}

fn maps_for(entity: &str, t: &Table, prefer: Option<&str>, how: &str) -> Vec<EntityMap> {
    key_columns(t, prefer)
        .into_iter()
        .map(|col| {
            let dt = col_type(t, &col).to_owned();
            EntityMap {
                entity: entity.to_owned(),
                table: t.qualified_name(),
                key_type: KeyType::from_pg(&dt),
                data_type: dt,
                column: col,
                how: how.to_owned(),
            }
        })
        .collect()
}

fn usable(t: &Table) -> bool {
    (t.kind == "r" || t.kind == "p") && !t.is_partition
}

/// Propose where each entity name seen in the logs lives. Tried in order:
///
/// 1. **Foreign keys:** a single-column FK named like the id
///    (`customer_id`, `customerId`) anywhere in the schema points at the
///    table, whatever that table is called (`buyer_id → accounts`).
/// 2. **Names:** a table named after the entity (`order` → `orders`,
///    `category` → `categories`, `tbl_order`), preferring `public` or a
///    single schema; ambiguous names are skipped.
///
/// An entity can get several maps (primary key, then a unique UUID or
/// public-id column); each id value uses the first whose type fits it.
pub fn propose(snap: &CatalogSnapshot, entities: &BTreeSet<String>) -> Vec<EntityMap> {
    let by_name: HashMap<(String, String), &Table> = snap
        .tables
        .iter()
        .map(|t| ((t.schema.clone(), t.name.clone()), t))
        .collect();
    let mut out = Vec::new();
    for e in entities {
        // 1. Foreign keys.
        let mut targets: BTreeSet<(String, String, String)> = BTreeSet::new();
        for t in &snap.tables {
            for fk in &t.foreign_keys {
                if let ([col], [rcol]) = (fk.columns.as_slice(), fk.ref_columns.as_slice())
                    && (entity_from_key(col).as_deref() == Some(e.as_str()))
                {
                    targets.insert((fk.ref_schema.clone(), fk.ref_table.clone(), rcol.clone()));
                }
            }
        }
        let fk_pick = if targets.len() == 1 {
            targets.iter().next()
        } else {
            // Several targets: keep the one named after the entity, if unique.
            let named: Vec<_> = targets
                .iter()
                .filter(|(s, n, _)| {
                    by_name
                        .get(&(s.clone(), n.clone()))
                        .is_some_and(|t| name_matches(e, t))
                })
                .collect();
            (named.len() == 1).then(|| named[0])
        };
        if let Some((s, n, rcol)) = fk_pick
            && let Some(t) = by_name.get(&(s.clone(), n.clone()))
            && usable(t)
        {
            out.extend(maps_for(e, t, Some(rcol), "foreign key"));
            continue;
        }
        // 2. Names.
        let cands: Vec<&Table> = snap
            .tables
            .iter()
            .filter(|t| usable(t) && name_matches(e, t) && !key_columns(t, None).is_empty())
            .collect();
        let pick = match cands.as_slice() {
            [t] => Some(*t),
            [] => None,
            many => many
                .iter()
                .find(|t| t.schema == "public")
                .copied()
                .or_else(|| {
                    let schemas: BTreeSet<&str> = many.iter().map(|t| t.schema.as_str()).collect();
                    (schemas.len() == 1).then(|| many[0])
                }),
        };
        if let Some(t) = pick {
            out.extend(maps_for(e, t, None, "name"));
        }
    }
    out
}

/// Entity names that refer to `table` (inverse of [`propose`]), for finding
/// log records that mention one row.
pub fn entities_for_table(snap: &CatalogSnapshot, table: &str) -> BTreeSet<String> {
    let (schema, name) = split(table);
    let mut names: BTreeSet<String> = BTreeSet::new();
    for f in table_forms(&name) {
        names.insert(f.clone());
        for (one, many) in [("person", "people"), ("child", "children")] {
            if let Some(stem) = f.strip_suffix(many) {
                names.insert(format!("{stem}{one}"));
            }
        }
        if let Some(stem) = f.strip_suffix("ies") {
            names.insert(format!("{stem}y"));
        }
        if let Some(stem) = f.strip_suffix("es") {
            names.insert(stem.to_owned());
        }
        if let Some(stem) = f.strip_suffix('s') {
            names.insert(stem.to_owned());
        }
    }
    for t in &snap.tables {
        for fk in &t.foreign_keys {
            if fk.ref_table == name
                && (schema.is_empty() || fk.ref_schema == schema)
                && let [col] = fk.columns.as_slice()
                && let Some(e) = entity_from_key(col)
            {
                names.insert(e);
            }
        }
    }
    // Keep only names that really resolve to this table.
    let resolved = propose(snap, &names);
    names.retain(|n| resolved.iter().any(|m| &m.entity == n && m.table == table));
    names
}

/// Existence (and creation time, when the table has a time axis) of rows.
pub trait RowLookup: Send {
    /// For each key that exists: `Some(created_us)` or `None` when unknown.
    fn lookup<'a>(
        &'a mut self,
        map: &'a EntityMap,
        keys: &'a [String],
    ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub event_id: String,
    pub source_id: String,
    pub event_ts_ms: i64,
    pub table: String,
    pub key: String,
    /// Field or pattern the id came from (`order_id`, `order_id text`).
    pub via: String,
    pub exists: bool,
    pub weak: bool,
    pub row_created_us: Option<i64>,
    /// The event is more than an hour earlier than the row's creation time.
    pub before_row: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CorrelationReport {
    pub mappings: Vec<EntityMap>,
    pub links: Vec<Link>,
    /// Entity names seen with no table mapping, and how often.
    pub unmapped: BTreeMap<String, u64>,
    /// Ids whose value did not fit the key type (e.g. `order_id=abc` for a bigint key).
    pub type_mismatch: u64,
    /// Lookups that failed (`table.column: error`); their ids are left out.
    #[serde(default)]
    pub errors: Vec<String>,
    pub events: u64,
    pub lookups: u32,
    pub claims: Vec<Claim>,
    pub truncated: bool,
}

/// Bound on distinct keys verified per table in one run.
pub const MAX_KEYS_PER_TABLE: usize = 100_000;

/// The spelling PostgreSQL returns for `v` as `kt::text` (lowercase UUIDs,
/// integers without leading zeros), so lookups match what the logs wrote.
pub fn normalize_key(kt: KeyType, v: &str) -> String {
    match kt {
        KeyType::Uuid => v.to_ascii_lowercase(),
        KeyType::Integer => {
            let t = v.trim_start_matches('0');
            if t.is_empty() {
                "0".into()
            } else {
                t.to_owned()
            }
        }
        KeyType::Text => v.to_owned(),
    }
}

pub fn is_weak(kt: KeyType, v: &str) -> bool {
    kt == KeyType::Integer && v.len() < 6
}

pub async fn correlate(
    events: &[EvidenceEvent],
    mappings: Vec<EntityMap>,
    lookup: &mut dyn RowLookup,
) -> Result<CorrelationReport, String> {
    let mut by_entity: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, m) in mappings.iter().enumerate() {
        by_entity.entry(m.entity.as_str()).or_default().push(i);
    }
    let mut rep = CorrelationReport {
        events: events.len() as u64,
        ..CorrelationReport::default()
    };
    // map index -> distinct keys
    let mut keys: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    // (event idx, map idx, key, via)
    let mut cands: Vec<(usize, usize, String, String)> = Vec::new();
    for (i, ev) in events.iter().enumerate() {
        let mut seen: BTreeSet<(usize, String)> = BTreeSet::new();
        for id in &ev.ids {
            let IdKind::Entity(name) = &id.kind else {
                continue;
            };
            let Some(idxs) = by_entity.get(name.as_str()) else {
                *rep.unmapped.entry(name.clone()).or_default() += 1;
                continue;
            };
            let Some(&mi) = idxs
                .iter()
                .find(|&&mi| mappings[mi].key_type.fits(&id.value))
            else {
                rep.type_mismatch += 1;
                continue;
            };
            let value = normalize_key(mappings[mi].key_type, &id.value);
            if !seen.insert((mi, value.clone())) {
                continue; // same id twice in one record (field and text)
            }
            let set = keys.entry(mi).or_default();
            if set.len() >= MAX_KEYS_PER_TABLE && !set.contains(&value) {
                rep.truncated = true;
                continue;
            }
            set.insert(value.clone());
            cands.push((i, mi, value, id.source.clone()));
        }
    }
    let mut found: HashMap<(usize, String), Option<i64>> = HashMap::new();
    let mut failed: BTreeSet<usize> = BTreeSet::new();
    for (&mi, ks) in &keys {
        let ks: Vec<String> = ks.iter().cloned().collect();
        for chunk in ks.chunks(1000) {
            rep.lookups += 1;
            match lookup.lookup(&mappings[mi], chunk).await {
                Ok(r) => {
                    for (k, created) in r {
                        found.insert((mi, k), created);
                    }
                }
                Err(e) => {
                    // One bad table must not hide the others' links.
                    let m = &mappings[mi];
                    rep.errors.push(format!("{}.{}: {e}", m.table, m.column));
                    failed.insert(mi);
                    break;
                }
            }
        }
    }
    for (i, mi, key, via) in cands {
        if failed.contains(&mi) {
            continue;
        }
        let ev = &events[i];
        let m = &mappings[mi];
        let created = found.get(&(mi, key.clone()));
        let row_created_us = created.copied().flatten();
        rep.links.push(Link {
            event_id: ev.event_id.clone(),
            source_id: ev.source_id.clone(),
            event_ts_ms: ev.timestamp_ms,
            weak: is_weak(m.key_type, &key),
            exists: created.is_some(),
            before_row: row_created_us.is_some_and(|c| ev.timestamp_ms * 1000 < c - 3_600_000_000),
            row_created_us,
            table: m.table.clone(),
            key,
            via,
        });
    }
    rep.claims = claims(&rep);
    rep.mappings = mappings;
    Ok(rep)
}

fn split(t: &str) -> (String, String) {
    t.split_once('.')
        .map_or((String::new(), t.to_owned()), |(a, b)| {
            (a.to_owned(), b.to_owned())
        })
}

/// Summary claims per table, plus one claim per missing-row reference (first 100).
fn claims(rep: &CorrelationReport) -> Vec<Claim> {
    let mut out = Vec::new();
    let mut per: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new(); // (links to existing, missing, weak)
    for l in &rep.links {
        let e = per.entry(l.table.as_str()).or_default();
        if l.exists {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
        if l.weak {
            e.2 += 1;
        }
    }
    for (table, (ok, missing, weak)) in &per {
        let (schema, t) = split(table);
        let mut b = ClaimBuilder::inferred(
            ClaimKind::EvidenceLink,
            Subject::Table {
                schema: schema.clone(),
                table: t.clone(),
            },
            Confidence::clamped(if *weak > 0 { 0.6 } else { 0.8 }),
            "correlate",
        )
        .param("source", "evidence")
        .param("record", format!("{} records", ok + missing))
        .param(
            "row",
            format!("{ok} existing row(s) of {table} ({missing} reference(s) to absent rows)"),
        )
        .param("via", "entity ids mapped by foreign key or table name")
        .evidence(Evidence::Aggregate {
            query_id: "correlate.lookup".into(),
            metric: format!("links[{table}]"),
            value: *ok as f64,
        })
        .caveat(LimitCode::LogsOnlyWhatWasLogged)
        .caveat(LimitCode::NoCauses);
        if *weak > 0 {
            b = b.caveat(LimitCode::WeakId);
        }
        if let Ok(c) = b.build() {
            out.push(c);
        }
    }
    for l in rep.links.iter().filter(|l| !l.exists).take(100) {
        let (schema, t) = split(&l.table);
        if let Ok(c) = ClaimBuilder::inferred(
            ClaimKind::EvidenceLink,
            Subject::Row {
                schema: schema.clone(),
                table: t.clone(),
                pk: l.key.clone(),
            },
            Confidence::clamped(0.7),
            "correlate",
        )
        .param("source", &l.source_id)
        .param("record", &l.event_id)
        .param("row", format!("{} key {} (no such row)", l.table, l.key))
        .param("via", &l.via)
        .evidence(Evidence::Absence {
            what: format!("{} key {}", l.table, l.key),
            searched: "key lookup".into(),
        })
        .build()
        {
            out.push(c);
        }
    }
    out
}

/// Precision/recall against labelled references: `(line, table, key, exists)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LinkScore {
    pub predicted: usize,
    pub truth: usize,
    pub correct: usize,
    pub precision: f64,
    pub recall: f64,
    pub missing_predicted: usize,
    pub missing_truth: usize,
    pub missing_correct: usize,
    pub weak_links: usize,
}

pub fn score(
    pred: &[(u64, String, String, bool, bool)],
    truth: &[(u64, String, String, bool)],
) -> LinkScore {
    let t: BTreeSet<(u64, &str, &str)> = truth
        .iter()
        .map(|(l, t, k, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let tm: BTreeSet<(u64, &str, &str)> = truth
        .iter()
        .filter(|x| !x.3)
        .map(|(l, t, k, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let p: BTreeSet<(u64, &str, &str)> = pred
        .iter()
        .map(|(l, t, k, _, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let pm: BTreeSet<(u64, &str, &str)> = pred
        .iter()
        .filter(|x| !x.3)
        .map(|(l, t, k, _, _)| (*l, t.as_str(), k.as_str()))
        .collect();
    let correct = p.intersection(&t).count();
    let mc = pm.intersection(&tm).count();
    LinkScore {
        predicted: p.len(),
        truth: t.len(),
        correct,
        precision: if p.is_empty() {
            0.0
        } else {
            correct as f64 / p.len() as f64
        },
        recall: if t.is_empty() {
            0.0
        } else {
            correct as f64 / t.len() as f64
        },
        missing_predicted: pm.len(),
        missing_truth: tm.len(),
        missing_correct: mc,
        weak_links: pred.iter().filter(|x| x.4).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_types_and_weakness() {
        assert!(KeyType::Integer.fits("123"));
        assert!(!KeyType::Integer.fits("12a"));
        assert!(KeyType::Uuid.fits("0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(!KeyType::Uuid.fits("0f8fad5b"));
        assert!(is_weak(KeyType::Integer, "4242"));
        assert!(!is_weak(KeyType::Integer, "424242"));
        assert!(!is_weak(KeyType::Uuid, "x"));
        assert_eq!(
            plural_forms("category"),
            vec!["categorys", "category", "categoryes", "categories"]
        );
    }

    use strata_profiler::schema::{Column, ForeignKey, Index};

    fn col(name: &str, ty: &str) -> Column {
        Column {
            name: name.into(),
            position: 1,
            data_type: ty.into(),
            not_null: true,
            default_expr: None,
            identity: None,
            generated: None,
        }
    }

    fn table(schema: &str, name: &str, cols: &[(&str, &str)], pk: &str) -> Table {
        Table {
            oid: 1,
            schema: schema.into(),
            name: name.into(),
            kind: "r".into(),
            is_partition: false,
            row_estimate: 10.0,
            estimated_bytes: 0,
            frozen_xid_age: None,
            last_analyze: None,
            columns: cols.iter().map(|(n, t)| col(n, t)).collect(),
            primary_key: vec![pk.into()],
            foreign_keys: vec![],
            indexes: vec![],
        }
    }

    fn fk(col: &str, rs: &str, rt: &str) -> ForeignKey {
        ForeignKey {
            name: format!("{col}_fk"),
            columns: vec![col.into()],
            ref_schema: rs.into(),
            ref_table: rt.into(),
            ref_columns: vec!["id".into()],
            validated: true,
            deferrable: false,
            has_supporting_index: true,
        }
    }

    fn uniq(c: &str) -> Index {
        Index {
            name: format!("{c}_key"),
            key_columns: vec![c.into()],
            unique: true,
            primary: false,
            valid: true,
            partial: false,
        }
    }

    /// A schema that does not follow `order_id → orders` naming.
    fn realistic() -> CatalogSnapshot {
        let mut accounts = table(
            "app",
            "accounts",
            &[("id", "bigint"), ("public_id", "uuid"), ("email", "text")],
            "id",
        );
        accounts.indexes = vec![uniq("public_id"), uniq("email")];
        let mut orders = table(
            "app",
            "tbl_order",
            &[
                ("id", "bigint"),
                ("buyer_id", "bigint"),
                ("person_id", "integer"),
            ],
            "id",
        );
        orders.foreign_keys = vec![
            fk("buyer_id", "app", "accounts"),
            fk("person_id", "app", "people"),
        ];
        let people = table("app", "people", &[("id", "integer")], "id");
        let items = table("app", "OrderItems", &[("id", "uuid")], "id");
        CatalogSnapshot {
            database: "d".into(),
            server_version_num: 160000,
            tables: vec![accounts, orders, people, items],
            truncated: false,
            catalog_hash: String::new(),
        }
    }

    #[test]
    fn proposes_by_foreign_key_name_and_unique_columns() {
        let snap = realistic();
        let ents: BTreeSet<String> = [
            "buyer",
            "order",
            "person",
            "order_item",
            "account",
            "nothing",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let maps = propose(&snap, &ents);
        let get = |e: &str| -> Vec<(String, String, String)> {
            maps.iter()
                .filter(|m| m.entity == e)
                .map(|m| (m.table.clone(), m.column.clone(), m.how.clone()))
                .collect()
        };
        // FK `buyer_id → accounts`: PK first, then the unique uuid; never the email.
        assert_eq!(
            get("buyer"),
            vec![
                ("app.accounts".into(), "id".into(), "foreign key".into()),
                (
                    "app.accounts".into(),
                    "public_id".into(),
                    "foreign key".into()
                )
            ]
        );
        assert_eq!(
            get("order"),
            vec![("app.tbl_order".into(), "id".into(), "name".into())]
        );
        assert_eq!(get("person")[0].0, "app.people");
        assert_eq!(get("order_item")[0].0, "app.OrderItems");
        assert_eq!(get("account").len(), 2);
        assert!(get("nothing").is_empty());
        let e = entities_for_table(&snap, "app.accounts");
        assert!(e.contains("account") && e.contains("buyer"), "{e:?}");
    }

    struct Fake;
    impl RowLookup for Fake {
        fn lookup<'a>(
            &'a mut self,
            map: &'a EntityMap,
            keys: &'a [String],
        ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>> {
            Box::pin(async move {
                if map.table == "app.people" {
                    return Err("permission denied for table people".into());
                }
                let have = ["42", "0f8fad5b-d9cb-469f-a165-70867728950e"];
                Ok(keys
                    .iter()
                    .filter(|k| have.contains(&k.as_str()))
                    .map(|k| (k.clone(), None))
                    .collect())
            })
        }
    }

    fn ev(id: &str, ids: &[(&str, &str)]) -> EvidenceEvent {
        let mut e = EvidenceEvent {
            source_id: "cw".into(),
            event_id: id.into(),
            timestamp_ms: 1_700_000_000_000,
            ts_provenance: strata_evidence_sources::TsProvenance::SourceTimestamp,
            ingestion_ms: None,
            level: None,
            message: "x".into(),
            truncated: false,
            fields: None,
            stream: String::new(),
            group: String::new(),
            raw_ref: strata_evidence_sources::RawRef::File {
                path: "x".into(),
                byte_offset: 0,
                byte_len: 0,
            },
            ids: vec![],
            joined: 1,
        };
        e.ids = ids
            .iter()
            .map(|(k, v)| strata_evidence_sources::ExtractedId {
                kind: IdKind::Entity((*k).into()),
                value: (*v).into(),
                source: format!("{k}_id"),
                provenance: strata_evidence_sources::IdProvenance::Field,
            })
            .collect();
        e
    }

    #[tokio::test]
    async fn uuid_values_use_the_unique_column_and_errors_stay_local() {
        let snap = realistic();
        let ents: BTreeSet<String> = ["buyer", "person"].iter().map(|s| s.to_string()).collect();
        let maps = propose(&snap, &ents);
        let events = vec![
            ev("e1", &[("buyer", "0042")]),
            ev("e2", &[("buyer", "0F8FAD5B-D9CB-469F-A165-70867728950E")]),
            ev("e3", &[("buyer", "999999")]),
            ev("e4", &[("person", "7")]),
        ];
        let rep = correlate(&events, maps, &mut Fake)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let l = |id: &str| rep.links.iter().find(|l| l.event_id == id).cloned();
        let e1 = l("e1").unwrap_or_else(|| panic!("e1"));
        assert!(e1.exists && e1.key == "42");
        let e2 = l("e2").unwrap_or_else(|| panic!("e2"));
        assert!(e2.exists && e2.key == "0f8fad5b-d9cb-469f-a165-70867728950e");
        assert!(!l("e3").unwrap_or_else(|| panic!("e3")).exists);
        assert!(
            l("e4").is_none(),
            "failed table must not report absent rows"
        );
        assert_eq!(rep.errors.len(), 1);
    }
}
