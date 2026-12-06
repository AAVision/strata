# ADR-0010: Evidence adapters behind cargo features

**Status:** Proposed

## Context
The AWS SDK is large and slows builds for contributors who only work on the DB engine.

## Decision
Each adapter crate is optional in `cli` and the desktop app via features (`source-files` default on; `source-cloudwatch`, `source-grafana`, `source-otel` default on for release builds, off in `--no-default-features` dev builds).

## Consequences
More build configurations to test. CI definitions include a no-default-features job.
