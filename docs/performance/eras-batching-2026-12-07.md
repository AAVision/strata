# Dig Site scan: batched sampling (2026-12-07)

## What was slow

A scan sampled each table with one query per sub-range: 256 windows × 8 sub-ranges ≈ 2,050 queries per table, each in its own read-only transaction (BEGIN, SET LOCAL timeouts, read-only check, query, COMMIT ≈ 5 round trips). Tables ran one after another. On a database across a network, a scan spent almost all its time waiting for round trips: about 10,000 per table.

## What changed

- **Batched sampling.** Up to 256 sub-ranges go in one statement: `unnest($1::text[], $2::text[]) WITH ORDINALITY` joined `LATERAL` to the same `WHERE axis >= lo AND axis < hi ORDER BY axis LIMIT n`. Each range is still an index range scan and returns the same rows in the same order. The statement passes the read-only SQL guard (unit test `every_generated_statement_passes_the_guard`).
- **Fallback.** If the batched statement is ever refused, the table is sampled one range per query as before; the report notes it.
- **Two tables at a time** (the session pool has two connections); report order unchanged.
- **One query fewer per table:** the UUIDv7 key probe runs only when a table has no other time axis.

## Measured (in-memory fixture, XS, seed 42, default options)

`crates/eras/tests/batching.rs` scans every fixture table twice: once one range per call, once batched. Results are compared field by field (identical), and calls are counted as round-trip stand-ins:

| table | one by one | batched |
| --- | ---: | ---: |
| shop.customers | 807 | 11 |
| shop.orders | 2,056 | 16 |
| shop.order_items | 2,049 | 9 |
| shop.payments | 2,053 | 13 |
| shop.events | 2,051 | 11 |
| shop.audit_log | 801 | 5 |
| shop.sessions | 803 | 7 |
| **total** | **10,620** | **72** (148× fewer) |

The remaining calls are the window plan (min, max, histogram), one EXPLAIN and the refinement probes (sequential by design: each probe depends on the previous one). CPU time for the analysis is about 85 ms per table in a release build, so the round trips dominated.

## Expected effect on a real database (not measured here)

Waiting time falls roughly 150× from batching, and up to about 2× more from scanning two tables at a time. Wall time for a scan over a network should drop from minutes or hours to seconds or minutes. Database work per row is unchanged: the same index range scans run, now in fewer statements. Not measured against PostgreSQL in this environment (no database was used, per the project rules); TESTING.md §4.4 says how to time it.
