# ADR-0005: Layered read-only enforcement with an allow-list SQL guard

**Status:** Proposed

## Context
A single safeguard can fail: poolers drop startup parameters, side-effecting functions are legal in read-only transactions, and a role may have write grants.

## Decision
Five layers: recommended RO role; startup `default_transaction_read_only=on` + timeouts; explicit `BEGIN … READ ONLY` + `SET LOCAL` timeouts per unit of work, ended with ROLLBACK; a `sqlparser`-based guard accepting only single SELECT/VALUES or EXPLAIN-without-ANALYZE, with a function allow-list and no locking clauses; no user-typed SQL in v1. Details in `security.md`.

## Consequences
Adds the `sqlparser` dependency and small per-statement parse overhead (microseconds, negligible against network round-trips). Allow-list maintenance is needed when the builder gains functions.
