use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use stratadb_core::{Claim, ClaimBuilder, ClaimKind, Evidence, Subject};
use stratadb_store::{Store, repo};

fn claims(n: usize) -> Vec<Claim> {
    (0..n)
        .map(|i| {
            ClaimBuilder::observed(
                ClaimKind::TableExists,
                Subject::Table {
                    schema: "public".into(),
                    table: format!("t{i}"),
                },
                "bench",
            )
            .param("table", format!("public.t{i}"))
            .param("rows", i)
            .evidence(Evidence::CatalogFact {
                query_id: "q".into(),
                description: "pg_class".into(),
            })
            .build()
            .expect("claim")
        })
        .collect()
}

fn bench(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(dir.path().join("bench.db")).expect("open");
    let mut g = c.benchmark_group("store");
    const N: usize = 1000;
    g.throughput(Throughput::Elements(N as u64));
    g.sample_size(20);
    g.bench_function("insert_1000_claims_one_job", |b| {
        b.iter_batched(
            || claims(N),
            |batch| {
                store
                    .write(move |c| repo::insert_claims(c, &batch))
                    .expect("write")
            },
            BatchSize::LargeInput,
        )
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
