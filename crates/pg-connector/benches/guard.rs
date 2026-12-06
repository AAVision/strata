use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use stratadb_pg_connector::guard::check;

const WINDOW_QUERY: &str = "SELECT count(*) AS n, count(*) FILTER (WHERE c IS NULL) AS nulls, \
    avg(length(c)) AS avg_len FROM (SELECT c FROM public.orders WHERE created_at >= $1 \
    AND created_at < $2 ORDER BY created_at LIMIT 256) s";

fn bench(c: &mut Criterion) {
    let mut g = c.benchmark_group("guard");
    g.throughput(Throughput::Elements(1));
    g.bench_function("check_window_query", |b| {
        b.iter(|| check(black_box(WINDOW_QUERY)))
    });
    g.bench_function("check_select_1", |b| {
        b.iter(|| check(black_box("SELECT 1")))
    });
    g.bench_function("reject_multi", |b| {
        b.iter(|| check(black_box("SELECT 1; DELETE FROM t")))
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
