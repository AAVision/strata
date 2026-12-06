# ADR-0008: No external plugin API in v1

**Status:** Accepted (required by the brief)

## Context
External plugins (WASM, subprocess) add a security surface and an API stability burden.

## Decision
Built-in adapters only. The `EvidenceSource` trait is object-safe and its request, outcome and event types are serde-serializable, so a future subprocess (JSON-RPC over stdio) or WASM host could wrap it without redesign.

## Consequences
Third parties can't add sources without forking in v1.
