# ADR-0003: Local store: rusqlite with a single writer thread

**Status:** Proposed

## Context
We need WAL-mode, batched, transactional writes, precise PRAGMA control, and an embedded SQLite on all OSes. SQLx-SQLite is an option, since SQLx is already used for Postgres.

## Decision
Use `rusqlite` with the `bundled` feature. One dedicated writer thread owns the write connection and consumes a bounded command channel, batching into transactions. Reads use a small read-only connection pool. Async callers communicate over channels.

## Consequences
Deterministic write batching and no async-over-sync-SQLite overhead or pool write contention. We lose SQLx compile-time query checking for SQLite, compensated by typed repository functions and tests. Revisit if the writer thread becomes a measured bottleneck.
