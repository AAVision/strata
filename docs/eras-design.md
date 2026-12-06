# Era detection design (Phase 2 target)

## 1. Pipeline

1. **Per-column signal series.** For each column we read the sequence of WindowSummaries from the store, one column at a time, about 1 MB per column at 2000 windows.
2. **Detectors**, all deterministic and explainable:

| Change kind | Signal | Method |
|---|---|---|
| Vocabulary change | top-K value hashes and frequencies | Set difference with minimum support, plus PSI on the categorical distribution (other-bucket included) |
| Format / shape change | shape-class histogram | PSI or Jensen–Shannon distance between adjacent segments |
| Null pattern shift | null rate series | PELT (penalised, L2 cost, penalty = BIC-style `k·σ²·ln n`) |
| Numeric scale (cents→units) | magnitude histogram, integer fraction, divisible-by-100 fraction, quantiles | Two-sample KS on reservoirs + PELT on log10(median); a jump of ≈2.0 in log10 is labelled "×100 scale shift candidate" |
| JSON shape | key-path hash sets, type per key | Jaccard distance between segments; per-key appearance/disappearance with support |
| Encoding / whitespace | ratio series | PELT or binary segmentation |

3. **Persistence filter.** A change must hold for at least `k` consecutive windows on each side (default k = 3). A shorter deviation becomes a **fossil** (point anomaly), not a boundary.
4. **Multiple-testing control.** Many columns × many candidate points produce false positives. Detector p-values are adjusted with Benjamini–Hochberg at the target FDR (default q = 0.05). The **sensitivity** setting maps to (q, k, minimum effect size):

| Sensitivity | q | k | min PSI | min Jaccard distance |
|---|---|---|---|---|
| Conservative (default) | 0.01 | 4 | 0.25 | 0.3 |
| Balanced | 0.05 | 3 | 0.2 | 0.2 |
| Sensitive | 0.1 | 2 | 0.1 | 0.1 |

The default is Conservative, because the brief prefers missing a weak boundary over noise.

5. **Merge columns into table boundaries.** Column change points within `merge_tolerance` windows of each other merge into one table-level boundary listing all the changed columns.
6. **Boundary refinement.** A boundary is first known only to lie between windows i and i+1. We then bisect that axis range with small targeted samples, asking "does this sub-range follow the before or the after convention?". The search is bounded by `max_refine_queries` (default 8 per boundary) and gives a narrow interval `[lo, hi]`. If the mixture doesn't separate cleanly (both conventions interleaved), the boundary is marked **gradual** and its range is not narrowed.
7. **Before/after summaries.** Each changed column gets a summary of the dominant shapes, value hashes (labels per ADR-0004), null rate, quantiles and JSON keys added or removed.

## 2. Boundary confidence

```text
conf = clamp( w1·s(effect) + w2·s(persistence) + w3·s(sample) + w4·(1 − q_adj) − penalties , 0, 1)
penalties: sampled-only (tablesample) 0.1; stale stats plan 0.05; gradual 0.1
```

The weights are fixed per release and published. Phase 2 checks calibration against fixtures and reports a reliability table. If calibration is poor, the doc says so, and the confidence is labelled "heuristic".

## 3. Cross-table faults

Inputs are boundaries on time axes only (direct timestamps or UUIDv7). Boundary intervals are clustered with a sweep line using tolerance τ (default: 1% of the shared time extent, minimum 1 hour, configurable).

Fault confidence considers the number of distinct tables, the tightness of the overlap, and a null model. With the per-table boundary rates λᵢ over the extent T, it estimates the probability that ≥ m tables land within τ by chance. If that probability is > 0.05, the cluster is shown as a weak co-occurrence, not a fault.

Faults are always Inferred. The statement template is: "Boundaries in N tables fall within [lo, hi]". It never says why.

## 4. Evaluation against ground truth

The fixture generator writes `ground_truth.json` listing injected defects: table, column(s), kind, and the true axis position or range.

- A predicted boundary **matches** a truth item if their intervals overlap within tolerance `δ_eval` (default 1 window) and at least one truth column is among the predicted changed columns.
- We report precision, recall and F1 per defect kind and overall, per sensitivity level and per sampling mode, plus the boundary localisation error (median and p90).
- Results go to `docs/performance/eras-eval-<date>.md`, with the generator seed and commit.

## 5. Complexity

| Step | Time | Memory |
|---|---|---|
| Window plan | O(1) queries (stats) or O(log N) index probes | O(W) |
| Signatures | O(W·m) index probes; Postgres work O(sampled rows); Rust O(sampled rows · C) | O(C · concurrency · sketch size) |
| PELT per column series | expected O(W), worst O(W²) | O(W) |
| Binary segmentation | O(W log W) | O(W) |
| KS per candidate | O(r log r), r = reservoir size | O(r) |
| Refinement | O(B · max_refine_queries) queries | O(1) per boundary |
| Fault clustering | O(B log B) | O(B) |

Here W = windows, C = columns and B = boundaries.
