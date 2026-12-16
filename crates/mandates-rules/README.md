# mandates-rules

Deterministic rules for delegation, controlled disclosure, negotiation, evidence review and dispatch in [Agent Mandates](https://github.com/mitos-systems/agent-mandates).

The host supplies authority and time, persists state and performs external actions. See the [integration invariants](https://github.com/mitos-systems/agent-mandates/blob/main/spec/invariants.md) for retry and replay requirements. The `agent-mandates` crate re-exports these rules and provides a prelude for applications.

Requires Rust 1.85 or newer. Licensed under MIT or Apache-2.0 at your option.
