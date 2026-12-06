# ADR-0012: PostgreSQL support matrix

**Status:** Proposed

## Context
Catalog columns and functions differ by version. PG 14 reached community end-of-life in November 2026.

## Decision
Test against PG 14, 15, 16, 17 and 18 in docker. Versions older than 14 are best-effort and unsupported, with version-gated queries. Hot standbys are supported.

## Consequences
Five-version integration matrix in CI definitions.
