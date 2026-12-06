# Benchmarks

- `harness/`: the `stratadb-bench` binary (macro benchmarks and regression comparison).
- Micro-benchmarks (criterion) live next to their crates: `crates/*/benches/`.

Reference datasets (XS, S, M, L) are defined in `docs/performance.md` §6 and produced by `fixtures/generator`. Results go to `docs/performance/` with hardware described generically (CPU architecture, cores, OS family).

```bash
cargo bench --workspace                                  # run micro-benchmarks
cargo bench --workspace --bench '*' -- --save-baseline main         # save a baseline
cargo bench --workspace --bench '*' -- --baseline main              # compare in criterion's output
cargo run -p stratadb-bench --release -- compare --baseline main --threshold-pct 10
cargo run -p stratadb-bench --release -- store-insert --rows 200000
```
