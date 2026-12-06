# ADR-0006: Default sampling: index-backed stratified windows

**Status:** Proposed

## Context
Full scans are unacceptable on prod-size tables. TABLESAMPLE SYSTEM is block-biased and BERNOULLI still reads every block.

## Decision
Windows come from `pg_stats.histogram_bounds` when available. Each window is sampled via m sub-range index probes with LIMIT. TABLESAMPLE SYSTEM with REPEATABLE is the fallback when the axis isn't indexed. Exhaustive keyset mode is opt-in and rate-limited. The bias of each mode is recorded on every result.

## Consequences
Requires an axis index for the best mode. Results carry sampling caveats. Validated against exhaustive mode in prototype P1.
