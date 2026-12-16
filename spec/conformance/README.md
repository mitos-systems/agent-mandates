# Verification scope

The [integration tests](../../crates/agent-mandates/tests) exercise authorization, budget conservation, projections, invalidation, bilateral and deliberative exchanges, cases, investigations, capacity and effects. The legacy fixture pins the v1 registry projection. The Rust and JSON Schema checks share valid and invalid [wire examples](../../crates/agent-mandates/tests/fixtures/wire.json).

TLC explores three finite abstractions. Each has one initial state and explicit stuttering.

| Model | Coverage |
| --- | --- |
| [Delegation](../formal/Delegation.tla) | One parent, one read-only child, three budget units, release and revocation |
| [Agreement](../formal/Agreement.tla) | Two parties, one offer, one possible counteroffer, either acceptance order |
| [Dispatch](../formal/Dispatch.tla) | Dispatch approval before or after reservation, cancellation, unknown result and reconciliation |

Run `python3 tools/formal.py` to model-check and regenerate the JSONL fixtures. Run with `--check` to compare with the committed files. The exporter reads the action-labelled DOT graph produced by TLC 2.19. It chooses a shortest path to each reachable state and appends each outgoing labelled action, excluding the explicit stuttering action. The resulting paths exercise all exported action edges. Rust tests replay those paths through the actual stores and compare the projected final states with TLC. Run `cargo test --workspace replay_` to isolate the replay tests.

These are bounded safety checks. They do not prove all Rust executions, liveness, arbitrary delegation depth or external delivery. Rejected commands, stale versions and retry conflicts have separate Rust tests.
