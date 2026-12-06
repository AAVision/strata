# ADR-0004: No raw values in the store; keyed hashes; live re-fetch for labels

**Status:** Proposed: needs your decision

## Context
The brief forbids storing raw row values, but era summaries are most useful when they show labels, e.g. `status: 'active' → 'ACTIVE'`.

## Decision
Store categorical values only as BLAKE3-keyed hashes (key in the OS keychain). When the UI or a report needs labels, re-fetch the top-K values for that column and window live from the database, masked by default, and never persist them. Exports include labels only if the user ticks "include live labels" at export time. Option B (not default): a per-column opt-in to persist labels for columns the user marks as non-sensitive enums. PostgreSQL enum type labels are schema metadata and may be stored.

## Consequences
Reports viewed offline (without DB access) show hashes plus shapes, not labels. The keyed hash prevents offline brute-forcing of low-cardinality values from a copied store.
