# Phase 0 review: decisions and inputs needed from you

Phase 0 contains documentation only: no feature code, no dependencies installed, no network calls, no git commits.

## Decisions to approve (or change)

1. **ADR-0004, no raw values:** keyed hashes in the store, with category labels re-fetched live from the DB for display and never persisted. Do you also want the optional per-column "persist labels for this non-sensitive enum" opt-in?
2. **ADR-0003:** `rusqlite` (single writer thread) rather than SQLx-SQLite for the local store.
3. **ADR-0006:** default sampling via index-backed stratified windows. Tables without an index on the axis fall back to `TABLESAMPLE SYSTEM`.
4. **ADR-0007:** default sensitivity *Conservative* (FDR 0.01, 4-window persistence).
5. **ADR-0012:** the PostgreSQL support matrix is 14–18.
6. **New crate `correlate`** in Phase 5e. It isn't in the brief's tree, and `architecture.md` §3 explains why it's needed.
7. **Message storage default for logs:** only templates, IDs and pointers are stored. Full messages are re-fetched on demand, and storing redacted messages is an opt-in per source.
8. **Proposed P1 exit criteria** for era detection (`prototypes.md`).

## Inputs needed

| Need | Why | When |
|---|---|---|
| ✅ Reference machine provided (details kept locally, not in the repo) | All performance numbers are tagged to it | Phase 1 |
| ✅ Docker installed | Fixture Postgres containers for integration tests and the demo | Phase 1 |
| Rust stable + Node LTS installed locally | Build and test | Phase 1 |
| Access to a Linux machine or VM with a desktop (WebKitGTK) | Canvas performance claims on Linux; Linux packaging | Phases 3, 6, 7 |
| A Windows machine or VM | Windows build, tests, NSIS packaging | Phases 6, 7 |
| ~250 GB free disk on some machine | Dataset `L` (100 GB tables) | Phase 6 only |
| *Optional:* AWS account + read-only IAM user, a Grafana instance with a service-account token | Live verification of adapters. Without them, adapters are documented as mock-only | 5b/5c |
| No code-signing certificates needed | Signing is out of scope (Phase 7 is unsigned) | – |

## Testing split (decided)

Claude verifies only the build and self-contained tests. You run everything that touches PostgreSQL or CloudWatch, following [`../TESTING.md`](../TESTING.md). Claude never creates a database.

## Repository note

Your local repo already has a GitHub remote (`origin`). Per the brief, I will never push, add remotes, or run `gh`. Committing is also left to you unless you ask me.
