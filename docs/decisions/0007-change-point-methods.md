# ADR-0007: Deterministic change-point detection with FDR control

**Status:** Proposed

## Context
Users must be able to see why a boundary exists, and noise must be suppressed.

## Decision
PSI / set difference / Jaccard / KS / PELT / binary segmentation over per-window summaries; persistence filter; Benjamini–Hochberg FDR; Conservative default sensitivity; bisection refinement. No ML models in v1.

## Consequences
Explainable and reproducible. May miss subtle multivariate shifts, which is acceptable per the brief.
