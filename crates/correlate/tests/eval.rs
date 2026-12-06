//! Correlation precision/recall on synthetic logs that reference fixture rows
//! (generator truth), verified against an in-memory row index of the same
//! fixture. No database.

use std::collections::{BTreeSet, HashMap};

use futures::future::BoxFuture;
use strata_correlate::{EntityMap, KeyType, RowLookup, correlate, propose, score};
use strata_evidence_sources::{CommonFilter, EvidenceSource, QueryRequest, RawRef, TimeRange};
use strata_fixtures::generate::{Counts, Size, customer_created_at, order_facts};
use strata_profiler::schema::{CatalogSnapshot, Column, Table};

struct MemLookup {
    seed: u64,
    counts: Counts,
}

impl RowLookup for MemLookup {
    fn lookup<'a>(
        &'a mut self,
        map: &'a EntityMap,
        keys: &'a [String],
    ) -> BoxFuture<'a, Result<HashMap<String, Option<i64>>, String>> {
        Box::pin(async move {
            let mut out = HashMap::new();
            for k in keys {
                let Ok(id) = k.parse::<u64>() else { continue };
                let created = match map.table.as_str() {
                    "shop.orders" if (1..=self.counts.orders).contains(&id) => {
                        Some(order_facts(self.seed, &self.counts, id).created_at)
                    }
                    "shop.customers" if (1..=self.counts.customers).contains(&id) => {
                        Some(customer_created_at(self.seed, &self.counts, id))
                    }
                    _ => None,
                };
                if let Some(s) = created {
                    out.insert(k.clone(), Some(s * 1_000_000));
                }
            }
            Ok(out)
        })
    }
}

fn table(name: &str) -> Table {
    Table {
        oid: 0,
        schema: "shop".into(),
        name: name.into(),
        kind: "r".into(),
        is_partition: false,
        row_estimate: 1.0,
        estimated_bytes: 0,
        frozen_xid_age: None,
        last_analyze: None,
        columns: vec![Column {
            name: "id".into(),
            position: 1,
            data_type: "bigint".into(),
            not_null: true,
            default_expr: None,
            identity: None,
            generated: None,
        }],
        primary_key: vec!["id".into()],
        foreign_keys: vec![],
        indexes: vec![],
    }
}

#[tokio::test]
async fn links_on_synthetic_logs() {
    let seed = 42;
    let (text, truth) = strata_fixtures::logs::generate(seed, Size::Xs, 5000);
    let dir = std::env::temp_dir().join(format!("strata-corr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("app.log");
    std::fs::write(&path, &text).expect("write");
    // Byte offset of each line start → 1-based line number.
    let mut line_at: HashMap<u64, u64> = HashMap::new();
    let mut off = 0u64;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        line_at.insert(off, i as u64 + 1);
        off += l.len() as u64;
    }

    let src = strata_source_files::FileSource::new("app-log", vec![path]).expect("src");
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let h = tokio::spawn(async move {
        let mut v = Vec::new();
        while let Some(b) = rx.recv().await {
            v.extend(b);
        }
        v
    });
    let req = QueryRequest {
        streams: vec![],
        range: TimeRange {
            start_ms: 0,
            end_ms: i64::MAX,
        },
        filter: CommonFilter::default(),
        max_events: 100_000,
        max_api_calls: 0,
        max_duration_ms: 0,
    };
    src.query(req, tx, Default::default()).await.expect("query");
    let events = h.await.expect("join");
    assert_eq!(events.len(), 5000);

    // Schema: the fixture tables, plus an unrelated "items" table to tempt false links.
    let snap = CatalogSnapshot {
        database: "fixture".into(),
        server_version_num: 160000,
        tables: [
            "customers",
            "orders",
            "order_items",
            "payments",
            "events",
            "audit_log",
            "items",
        ]
        .iter()
        .map(|n| table(n))
        .collect(),
        truncated: false,
        catalog_hash: String::new(),
    };
    let entities: BTreeSet<String> = events
        .iter()
        .flat_map(|e| &e.ids)
        .filter_map(|i| match &i.kind {
            strata_evidence_sources::IdKind::Entity(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let maps = propose(&snap, &entities);
    let mapped: Vec<(&str, &str)> = maps
        .iter()
        .map(|m| (m.entity.as_str(), m.table.as_str()))
        .collect();
    assert!(
        mapped.contains(&("order", "shop.orders"))
            && mapped.contains(&("customer", "shop.customers")),
        "{mapped:?}"
    );
    assert!(maps.iter().all(|m| m.key_type == KeyType::Integer));

    let counts = Counts::for_size(Size::Xs);
    let mut lookup = MemLookup { seed, counts };
    let rep = correlate(&events, maps, &mut lookup)
        .await
        .expect("correlate");

    let ev_line: HashMap<&str, u64> = events
        .iter()
        .filter_map(|e| match &e.raw_ref {
            RawRef::File { byte_offset, .. } => {
                line_at.get(byte_offset).map(|l| (e.event_id.as_str(), *l))
            }
            _ => None,
        })
        .collect();
    let pred: Vec<(u64, String, String, bool, bool)> = rep
        .links
        .iter()
        .filter_map(|l| {
            ev_line
                .get(l.event_id.as_str())
                .map(|line| (*line, l.table.clone(), l.key.clone(), l.exists, l.weak))
        })
        .collect();
    let tr: Vec<(u64, String, String, bool)> = truth
        .per_line
        .iter()
        .flat_map(|lt| {
            lt.refs
                .iter()
                .map(move |r| (lt.line, r.table.clone(), r.key.clone(), r.exists))
        })
        .collect();
    let s = score(&pred, &tr);
    eprintln!("{}", serde_json::to_string_pretty(&s).expect("json"));
    eprintln!(
        "unmapped entities: {:?}; type mismatches: {}; lookups: {}; before_row: {}",
        rep.unmapped,
        rep.type_mismatch,
        rep.lookups,
        rep.links.iter().filter(|l| l.before_row).count()
    );
    assert!(s.precision >= 0.99, "precision {}", s.precision);
    assert!(s.recall >= 0.99, "recall {}", s.recall);
    assert_eq!(s.missing_correct, s.missing_truth);
    assert_eq!(s.missing_predicted, s.missing_truth);
    assert!(
        rep.links.iter().all(|l| !l.before_row),
        "log times follow row creation in the fixture"
    );
    std::fs::remove_dir_all(&dir).ok();
}
