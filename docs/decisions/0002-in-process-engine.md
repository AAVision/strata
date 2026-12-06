# ADR-0002: In-process engine library, no sidecar or services

**Status:** Proposed

## Context
The brief asks for minimal dependencies and no microservices, and the CLI must be complete before any UI exists.

## Decision
All engine logic lives in library crates. `cli` and the Tauri backend are thin front ends calling the same functions. There is no local HTTP server, no daemon and no sidecar binary. Long work runs as jobs with cancellation tokens and progress streams.

## Consequences
Simple deployment and one process to profile. Crashes in the engine take down the UI, mitigated by `catch_unwind` at job boundaries plus a panic=unwind profile. A future plugin host would be a subprocess (ADR-0008).
