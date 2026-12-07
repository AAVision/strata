//! Every query the migration helper runs must pass the read-only SQL guard,
//! and the generated scripts must check counts, back up, and hold no values.

use strata_migrate::discover::{json_sql, sample_sql};
use strata_migrate::email::LowerMode;
use strata_migrate::plan::{
    Action, Plan, PlanInput, SourceInput, StepKind, count_sql, resolve, scripts, select_sql, steps,
    suggest_action,
};
use strata_migrate::profile::{profile_sql, samples_sql};
use strata_migrate::{Location, selfcheck};
use strata_pg_connector::guard::check;
use strata_profiler::schema::{CatalogSnapshot, Column, ForeignKey, Index, Table};

fn col(name: &str, ty: &str) -> Column {
    Column {
        name: name.into(),
        position: 0,
        data_type: ty.into(),
        not_null: false,
        default_expr: None,
        identity: None,
        generated: None,
    }
}

fn table(name: &str, cols: &[(&str, &str)], pk: &[&str]) -> Table {
    Table {
        oid: 1,
        schema: "public".into(),
        name: name.into(),
        kind: "r".into(),
        is_partition: false,
        row_estimate: 1000.0,
        estimated_bytes: 0,
        frozen_xid_age: None,
        last_analyze: None,
        columns: cols.iter().map(|(n, t)| col(n, t)).collect(),
        primary_key: pk.iter().map(|s| (*s).to_owned()).collect(),
        foreign_keys: vec![],
        indexes: vec![],
    }
}

fn snapshot() -> CatalogSnapshot {
    let users = table(
        "users",
        &[
            ("id", "bigint"),
            ("email", "character varying(255)"),
            ("backup_email", "text"),
        ],
        &["id"],
    );
    let mut orders = table(
        "orders",
        &[
            ("id", "bigint"),
            ("user_id", "bigint"),
            ("customer_email", "text"),
        ],
        &["id"],
    );
    orders.foreign_keys.push(ForeignKey {
        name: "orders_user_id_fkey".into(),
        columns: vec!["user_id".into()],
        ref_schema: "public".into(),
        ref_table: "users".into(),
        ref_columns: vec!["id".into()],
        validated: true,
        deferrable: false,
        has_supporting_index: true,
    });
    let mut newsletter = table(
        "newsletter",
        &[("id", "uuid"), ("Email Address", "citext")],
        &["id"],
    );
    newsletter.indexes.push(Index {
        name: "u".into(),
        key_columns: vec!["Email Address".into()],
        unique: true,
        primary: false,
        valid: true,
        partial: false,
    });
    let events = table(
        "events",
        &[("payload", "jsonb"), ("user_id", "bigint")],
        &[],
    );
    CatalogSnapshot {
        database: "app".into(),
        server_version_num: 160000,
        tables: vec![users, orders, newsletter, events],
        truncated: false,
        catalog_hash: String::new(),
    }
}

fn loc(table: &str, column: &str, path: &[&str], ty: &str) -> Location {
    Location {
        schema: "public".into(),
        table: table.into(),
        column: column.into(),
        json_path: path.iter().map(|s| (*s).to_owned()).collect(),
        data_type: ty.into(),
    }
}

fn input(mode: LowerMode) -> PlanInput {
    PlanInput {
        target: loc("users", "email", &[], "character varying(255)"),
        sources: vec![
            SourceInput {
                location: loc("orders", "customer_email", &[], "text"),
                action: Action::Compare,
            },
            SourceInput {
                location: loc("newsletter", "Email Address", &[], "citext"),
                action: Action::Normalize,
            },
            SourceInput {
                location: loc("events", "payload", &["customer", "email"], "jsonb"),
                action: Action::Link,
            },
            SourceInput {
                location: loc("users", "backup_email", &[], "text"),
                action: Action::Normalize,
            },
        ],
        mode,
        fill_target: true,
    }
}

fn guard_ok(what: &str, sql: &str) {
    if let Err(e) = check(sql) {
        panic!("{what} rejected by the guard: {e}\n{sql}");
    }
}

#[test]
fn every_read_query_passes_the_guard() {
    let snap = snapshot();
    for t in &snap.tables {
        let text: Vec<&str> = t
            .columns
            .iter()
            .filter(|c| strata_migrate::is_text_type(&c.data_type))
            .map(|c| c.name.as_str())
            .collect();
        if !text.is_empty() {
            guard_ok("sample", &sample_sql(t, &text));
        }
        guard_ok("json", &json_sql(t, "payload"));
    }
    for mode in [LowerMode::Whole, LowerMode::DomainOnly] {
        guard_ok("selfcheck", &selfcheck::check_sql(mode));
        let inp = input(mode);
        let r = resolve(&snap, &inp).expect("resolves");
        let mut all = vec![inp.target.clone()];
        all.extend(inp.sources.iter().map(|s| s.location.clone()));
        for l in &all {
            guard_ok("profile", &profile_sql(l, mode));
            guard_ok("samples", &samples_sql(l, mode));
        }
        let st = steps(&inp, &r);
        assert_eq!(
            st.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [
                StepKind::NormalizeTarget,
                StepKind::Link,
                StepKind::FillTarget,
                StepKind::NormalizeSource,
                StepKind::NormalizeSource
            ]
        );
        for s in &st {
            let sel = select_sql(&inp, &r, s).expect("select");
            guard_ok("step select", &sel);
            guard_ok("step count", &count_sql(&sel));
        }
    }
}

#[test]
fn suggestions_follow_the_schema() {
    let snap = snapshot();
    let t = loc("users", "email", &[], "text");
    let a = |l: Location| suggest_action(&snap, &t, &l).0;
    assert_eq!(
        a(loc("orders", "customer_email", &[], "text")),
        Action::Compare
    );
    assert_eq!(
        a(loc("newsletter", "Email Address", &[], "citext")),
        Action::Link
    );
    assert_eq!(
        a(loc("users", "backup_email", &[], "text")),
        Action::Normalize
    );
    assert_eq!(
        a(loc("events", "payload", &["email"], "jsonb")),
        Action::Link
    );
}

#[test]
fn invalid_inputs_are_refused() {
    let snap = snapshot();
    let mut i = input(LowerMode::Whole);
    i.sources[2].action = Action::Normalize; // JSON cannot be cleaned in place
    assert!(resolve(&snap, &i).is_err());
    let mut i = input(LowerMode::Whole);
    i.sources[1].action = Action::Compare; // newsletter has no FK to users
    assert!(resolve(&snap, &i).is_err());
    let mut i = input(LowerMode::Whole);
    i.target = loc("events", "payload", &["email"], "jsonb");
    assert!(resolve(&snap, &i).is_err());
}

#[test]
fn scripts_check_counts_back_up_and_hold_no_values() {
    let snap = snapshot();
    let inp = input(LowerMode::Whole);
    let r = resolve(&snap, &inp).expect("resolves");
    assert_eq!(
        r.link_column
            .get("public.events.payload#customer.email")
            .map(String::as_str),
        Some("user_id_by_email"),
        "events already has user_id, so the link column gets another name"
    );
    let mut st = steps(&inp, &r);
    for (i, s) in st.iter_mut().enumerate() {
        s.expected = Some(10 * (i as i64 + 1));
    }
    st[3].expected = None;
    let plan = Plan {
        id: "abcd1234".into(),
        database: "app".into(),
        created_at: "2026-12-07T12:00:00Z".into(),
        input: inp,
        resolved: r,
        steps: st,
        reviews: vec![],
        comparisons: vec![],
        warnings: vec![],
        duplicate_samples: vec![("jane@example.com".into(), vec!["Jane@example.com".into()])],
    };
    let s = scripts(&plan);
    assert!(s.migrate.trim_end().ends_with("COMMIT;"));
    assert!(s.dry_run.trim_end().ends_with("ROLLBACK;"));
    assert!(!s.dry_run.contains("\nCOMMIT;"));
    // One backup table per changing step (link steps are undone by dropping the column).
    assert_eq!(s.migrate.matches("CREATE TABLE").count(), 4);
    assert!(s.migrate.contains("\"_strata_abcd1234_step1\""));
    // Each counted step checks the backup size and the updated row count.
    assert!(s.migrate.contains("IF n <> 10 THEN"));
    assert_eq!(s.migrate.matches("IF n <> 10 THEN").count(), 2);
    assert!(s.migrate.contains("IF n <> 20 THEN"));
    assert!(s.migrate.contains("not checked against a preview"));
    assert!(s.migrate.contains("ADD COLUMN \"user_id_by_email\" bigint"));
    assert!(s.migrate.contains("NOT VALID"));
    assert!(
        s.rollback
            .contains("DROP COLUMN IF EXISTS \"user_id_by_email\"")
    );
    assert_eq!(s.rollback.matches("b.old_value").count(), 4);
    // Screen-only samples never reach the files.
    for f in [&s.migrate, &s.dry_run, &s.rollback, &s.readme] {
        assert!(!f.contains("jane@example.com"));
        assert!(!f.contains("Jane@example.com"));
    }
}

mod spider {
    use super::*;
    use strata_migrate::rules::Level;
    use strata_migrate::spider::{
        exact_sql, json_text_paths, link_path, linked_samples_sql, linked_sql, plain_candidates,
        profile_sql, sample_sql, samples_sql,
    };

    #[test]
    fn every_spider_query_passes_the_guard() {
        let snap = snapshot();
        let original = loc("users", "email", &[], "character varying(255)");
        guard_ok("profile", &profile_sql(&original));
        guard_ok("keys self-check", &selfcheck::keys_sql());
        let mut cands = plain_candidates(&snap, &original);
        cands.push(loc("events", "payload", &["customer", "email"], "jsonb"));
        assert!(
            !cands.iter().any(|c| c.id() == original.id()),
            "the original is not its own copy"
        );
        assert!(cands.iter().any(|c| c.id() == "public.users.backup_email"));
        assert!(
            cands.iter().any(|c| c.column == "user_id"),
            "id columns are candidates too"
        );
        guard_ok("sample", &sample_sql(&original, &cands));
        for c in &cands {
            guard_ok("exact", &exact_sql(&original, c));
            for l in Level::ALL {
                guard_ok("samples", &samples_sql(&original, c, l));
            }
            if let Some(sql) = linked_sql(&snap, &original, c) {
                guard_ok("linked", &sql);
                guard_ok(
                    "linked samples",
                    &linked_samples_sql(&snap, &original, c).expect("samples"),
                );
            }
        }
    }

    #[test]
    fn copies_find_their_way_to_the_original_row() {
        let snap = snapshot();
        let original = loc("users", "email", &[], "text");
        let via = |c: Location| link_path(&snap, &original, &c).map(|(_, fk)| fk);
        assert_eq!(
            via(loc("orders", "customer_email", &[], "text")),
            Some(Some("user_id".into()))
        );
        assert_eq!(via(loc("users", "backup_email", &[], "text")), Some(None));
        assert_eq!(via(loc("newsletter", "Email Address", &[], "citext")), None);
    }

    #[test]
    fn json_paths_are_listed() {
        let docs = vec![r#"{"customer":{"email":"a@x.com","age":3},"tags":["x"]}"#.to_owned(); 3];
        let p = json_text_paths(&docs);
        assert!(
            p.iter()
                .any(|(k, n)| k == &vec!["customer".to_owned(), "email".to_owned()] && *n == 3)
        );
        assert!(!p.iter().any(|(k, _)| k == &vec!["tags".to_owned()]));
    }
}

mod generic_plan {
    use super::*;
    use strata_migrate::generic::{
        CopyAction, CopyInput, GStepKind, GenericInput, GenericPlan, all_read_sql, resolve,
        scripts, steps, suggest,
    };
    use strata_migrate::rules::Level;

    fn input(levels: Vec<Level>, clean: bool) -> GenericInput {
        GenericInput {
            original: loc("users", "email", &[], "character varying(255)"),
            copies: vec![
                CopyInput {
                    location: loc("orders", "customer_email", &[], "text"),
                    action: CopyAction::Sync,
                },
                CopyInput {
                    location: loc("newsletter", "Email Address", &[], "citext"),
                    action: CopyAction::Align,
                },
                CopyInput {
                    location: loc("events", "payload", &["customer", "email"], "jsonb"),
                    action: CopyAction::Link,
                },
                CopyInput {
                    location: loc("users", "backup_email", &[], "text"),
                    action: CopyAction::Sync,
                },
                CopyInput {
                    location: loc("orders", "user_id", &[], "bigint"),
                    action: CopyAction::Ignore,
                },
            ],
            align_levels: levels,
            clean_original: clean,
            timeout_secs: 60,
        }
    }

    #[test]
    fn every_generic_query_passes_the_guard() {
        let snap = snapshot();
        for (levels, clean) in [
            (vec![Level::Spaces, Level::Case, Level::Format], true),
            (vec![Level::Case], false),
            (vec![Level::Spaces, Level::Format], false),
        ] {
            let i = input(levels, clean);
            let r = resolve(&snap, &i).expect("resolves");
            let sqls = all_read_sql(&i, &r);
            assert!(sqls.len() >= 8);
            for s in sqls {
                guard_ok("generic", &s);
            }
        }
    }

    #[test]
    fn suggestions_and_refusals() {
        let snap = snapshot();
        let o = loc("users", "email", &[], "text");
        assert_eq!(
            suggest(&snap, &o, &loc("orders", "customer_email", &[], "text")).0,
            CopyAction::Sync
        );
        assert_eq!(
            suggest(&snap, &o, &loc("users", "backup_email", &[], "text")).0,
            CopyAction::Sync
        );
        assert_eq!(
            suggest(
                &snap,
                &o,
                &loc("newsletter", "Email Address", &[], "citext")
            )
            .0,
            CopyAction::Align
        );
        assert_eq!(
            suggest(&snap, &o, &loc("events", "payload", &["email"], "jsonb")).0,
            CopyAction::Link
        );
        // A same-row copy that mostly disagrees is a different field: never overwrite it.
        let mut counts = std::collections::BTreeMap::new();
        counts.insert("same".to_owned(), 10);
        counts.insert("different".to_owned(), 90);
        let lc = strata_migrate::spider::LinkedCompare {
            via: "the same row".into(),
            fk_column: None,
            counts,
        };
        let (a, why) = strata_migrate::generic::suggest_with(
            &snap,
            &o,
            &loc("users", "backup_email", &[], "text"),
            Some(&lc),
        );
        assert_eq!(a, CopyAction::Align, "{why}");
        let mut i = input(vec![Level::Case], false);
        i.copies[1].action = CopyAction::Sync; // newsletter has no FK to users
        assert!(resolve(&snap, &i).is_err());
        let mut i = input(vec![Level::Case], false);
        i.copies[2].action = CopyAction::Align; // JSON cannot be changed in place
        assert!(resolve(&snap, &i).is_err());
        let i = input(vec![], false);
        assert!(
            resolve(&snap, &i).is_err(),
            "Align needs at least one kind of difference"
        );
    }

    #[test]
    fn scripts_are_checked_and_reversible() {
        let snap = snapshot();
        let i = input(vec![Level::Spaces, Level::Case, Level::Format], true);
        let r = resolve(&snap, &i).expect("resolves");
        let mut st = steps(&i, &r);
        assert_eq!(
            st.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [
                GStepKind::CleanOriginal,
                GStepKind::Sync,
                GStepKind::Align,
                GStepKind::Link,
                GStepKind::Sync
            ]
        );
        for (k, s) in st.iter_mut().enumerate() {
            s.expected = Some(100 + k as i64);
        }
        let plan = GenericPlan {
            id: "beef0001".into(),
            database: "app".into(),
            created_at: "now".into(),
            input: i,
            resolved: r,
            steps: st,
            reviews: vec![],
            warnings: vec![],
        };
        let s = scripts(&plan);
        assert!(s.migrate.trim_end().ends_with("COMMIT;"));
        assert!(s.dry_run.trim_end().ends_with("ROLLBACK;"));
        assert_eq!(
            s.migrate.matches("CREATE TABLE").count(),
            4,
            "one backup per in-place step"
        );
        assert_eq!(s.migrate.matches("IF n <> 100 THEN").count(), 2);
        assert!(s.migrate.contains("ADD COLUMN \"user_id_link\" bigint"));
        assert!(
            s.rollback
                .contains("DROP COLUMN IF EXISTS \"user_id_link\"")
        );
        assert_eq!(s.rollback.matches("b.old_value").count(), 4);
    }
}
