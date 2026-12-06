# ADR-0009: Dig Site rendering: Canvas2D first

**Status:** Proposed

## Context
WebKitGTK on Linux has the weakest WebGL support. The brief prefers d3+canvas or PixiJS and excludes three.js.

## Decision
Custom Canvas2D renderer with d3-scale, level-of-detail tiles from Rust, viewport culling and worker-side preparation. Adopt PixiJS only if Phase 3 measurements show Canvas2D missing 16 ms on the reference dataset.

## Consequences
Fewer dependencies and predictable on WebKitGTK. More hand-written drawing code.
