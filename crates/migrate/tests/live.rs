//! Against a real PostgreSQL (read-only). Not run by default:
//! `STRATA_TEST_PG_URL=postgres://... cargo test -p strata-migrate --test live -- --ignored --nocapture`
//! With the fixture database (TESTING.md §4.1) it also finds and plans
//! `shop.customers.email`. On any database the rules check must agree 100%.

#![allow(clippy::print_stdout)] // the live test prints what it found

use std::str::FromStr;

use strata_migrate::plan::{PlanInput, preview, scripts};
use strata_migrate::{LowerMode, discover, selfcheck};
use strata_pg_connector::{PgConnectOptions, ReadOnlyPool};
use strata_profiler::schema::{DiscoverOptions, discover as catalog};

async fn pool() -> ReadOnlyPool {
    let url = strata_core::env::var("TEST_PG_URL").expect("set STRATA_TEST_PG_URL");
    let base = PgConnectOptions::from_str(&url).expect("url");
    ReadOnlyPool::connect_with(base, Default::default())
        .await
        .expect("connect")
}

#[tokio::test]
#[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
async fn sql_rules_match_rust_rules() {
    let p = pool().await;
    let r = selfcheck::run(&p).await.expect("self-check");
    println!(
        "server {}: {}/{} agree",
        r.server_version, r.agreed, r.checked
    );
    for m in &r.mismatches {
        println!("MISMATCH {m:?}");
    }
    assert!(r.mismatches.is_empty());
    assert_eq!(
        r.checked,
        2 * strata_migrate::email::CORPUS.len() + 3 * strata_migrate::rules::CORPUS.len()
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
async fn discover_and_plan() {
    let p = pool().await;
    let snap = catalog(&p, DiscoverOptions::default())
        .await
        .expect("catalog");
    let d = discover::discover(&p, &snap, None, &|_, _, _| {})
        .await
        .expect("discover");
    for c in &d.candidates {
        println!(
            "{:<50} {:?} {}/{} {}",
            c.location.id(),
            c.found_by,
            c.looks_like,
            c.sampled,
            if c.suggested { "suggested" } else { "" }
        );
    }
    let Some(target) = d
        .candidates
        .iter()
        .find(|c| !c.location.is_json() && c.suggested)
        .map(|c| c.location.clone())
    else {
        println!("no email column found; nothing to plan");
        return;
    };
    let plan = preview(
        &p,
        &snap,
        PlanInput {
            target,
            sources: vec![],
            mode: LowerMode::Whole,
            fill_target: false,
        },
        "test".into(),
        &|_| {},
    )
    .await
    .expect("preview");
    println!("{}", scripts(&plan).readme);
    assert!(plan.steps.iter().all(|s| s.expected.is_some()));
}

#[tokio::test]
#[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
async fn spider_and_generic_plan() {
    use strata_migrate::generic::{CopyInput, GenericInput, preview as gpreview, suggest};
    use strata_migrate::rules::Level;
    use strata_migrate::spider::{CopyKind, SpiderOptions, run};
    let p = pool().await;
    let snap = catalog(&p, DiscoverOptions::default())
        .await
        .expect("catalog");
    let original = strata_migrate::Location {
        schema: "shop".into(),
        table: "customers".into(),
        column: "email".into(),
        json_path: vec![],
        data_type: "text".into(),
    };
    if !snap
        .tables
        .iter()
        .any(|t| t.schema == "shop" && t.name == "customers")
    {
        println!("not the fixture database; skipping");
        return;
    }
    let r = run(
        &p,
        &snap,
        &original,
        &SpiderOptions::default(),
        "test".into(),
        None,
        &|_| {},
    )
    .await
    .expect("spider");
    println!("{:?}", r.profile);
    for c in &r.copies {
        println!(
            "{:<50} {:?} {:?} linked {:?}",
            c.location.id(),
            c.kind,
            c.counts,
            c.linked.as_ref().map(|l| &l.counts)
        );
    }
    let copies: Vec<CopyInput> = r
        .copies
        .iter()
        .filter(|c| c.kind != CopyKind::Weak)
        .map(|c| CopyInput {
            location: c.location.clone(),
            action: suggest(&snap, &original, &c.location).0,
        })
        .collect();
    let plan = gpreview(
        &p,
        &snap,
        GenericInput {
            original,
            copies,
            align_levels: vec![Level::Spaces, Level::Case, Level::Format],
            clean_original: true,
            timeout_secs: 600,
        },
        "test".into(),
        &|_| {},
    )
    .await
    .expect("preview");
    for s in &plan.steps {
        println!("step {} {:?}: {}", s.n, s.expected, s.title);
    }
    assert!(plan.steps.iter().all(|s| s.expected.is_some()));
}
