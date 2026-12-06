# ADR-0011: Short READ COMMITTED transactions instead of a consistent snapshot

**Status:** Proposed

## Context
A REPEATABLE READ snapshot across a long scan would give consistency but holds back the xmin horizon on prod (vacuum bloat) and extends lock conflicts.

## Decision
One short READ ONLY READ COMMITTED transaction per window or lookup. Snapshot drift is recorded as a caveat.

## Consequences
Results may mix states for rows changed mid-scan. Acceptable for archaeology on mostly historical data.
