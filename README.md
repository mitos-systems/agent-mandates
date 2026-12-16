# Agent Mandates

Agent Mandates is an embeddable Rust library for agents acting on behalf of people or organizations. It checks delegated authority, controlled disclosure, negotiation, evidence, approval and delivery. All decisions use explicit host inputs. The library performs no network calls, storage operations or scheduling.

A buyer might authorize a desk to negotiate with a supplier. The desk can delegate read access to a researcher and allocate 15 work units from its own 60. The researcher can inspect quotes. Only a representative with the right mandate can propose terms. The host decides what an agreement means and whether to commit resources.

## Try it

Use a Rust toolchain with edition 2024 support. The workspace was tested with Rust 1.100.

```sh
cargo run --locked -p agent-mandates --example delegation
```

The [example](crates/agent-mandates/examples/delegation.rs) creates both representatives, exercises an allowed and a denied operation, and checks the remaining balance.

For a sibling checkout add this dependency, adjusting the path relative to your manifest.

```toml
[dependencies]
agent-mandates = { path = "../agent-mandates/crates/agent-mandates" }
```

Use `agent_mandates::*` for the public API. The [typed helpers](crates/mandates-contract/src/typed.rs) distinguish conversation and proposal revisions, work budgets and resource quantities while preserving v1 JSON. The underlying v1 records still accept shared `Pin`, `Version` and integer fields.

## Where to start

| Component | Responsibility |
| --- | --- |
| [mandates-contract](crates/mandates-contract) | Generated wire types, request validation, transition tables and typed constructors |
| [mandates-rules](crates/mandates-rules) | Deterministic state changes, checked projections and host policy interfaces |
| [agent-mandates](crates/agent-mandates) | Public entry point, runnable example, integration tests and compatibility fixtures |

1. Supply the principal's funding, limits and clock domain to `Registry::new`. Authenticate callers outside the library. Construct an `AuthoritySnapshot` from current host data.
2. Decode bounded JSON with `decode::<Command>` and apply it with a stable request key. A repeated identical command returns its prior receipt. Persist the updated state and receipt atomically.
3. Use `InformationSpace` and `ExchangeBook` to control disclosure and negotiate an exact offer. Serve authorized projections to agents and users. Complete store snapshots can contain private material.
4. Use `CaseWorkspace`, `InvestigationBook` and `DependencyGraph` to track evidence and review decisions. `CapacityScenario` evaluates hypothetical demand without reserving anything.
5. Resolve the basis for a real action through an application-owned `EffectPolicy`. Persist the reservation and dispatch intent before calling a connector. Serialize the final authority check with dispatch. Reconcile unknown delivery with the connector using the original dispatch key.

## Contract and checks

The [contract source](spec/contracts/README.md), [generated reference](spec/contracts/reference.md), [JSON Schema](spec/contracts/mandates.schema.json) and [invariants](spec/invariants.md) describe v1. Generated artifacts are checked in. Builds require only Cargo and the Rust dependencies.

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
python3 tools/generate.py --check
python3 tools/schema.py
python3 tools/formal.py --check
```

The final three commands require Python 3.10 or newer, rustfmt, the Python package `jsonschema` with Draft 2020-12 support, and TLC on PATH. See [conformance](spec/conformance/README.md) for the scope of the model checks.

## Integration and distribution

This repository has no runtime dependency on Coreframe or Mitos. For an existing Rust application importing `coreframe_representatives`, Cargo can alias the package during migration.

```toml
coreframe-representatives = { package = "agent-mandates", path = "../agent-mandates/crates/agent-mandates" }
```

This covers the common root-level rule API. Coreframe's native entity storage, namespace operations and kernel snapshot adapter remain in Coreframe. A host needing those operations must keep its adapter. The standalone registry stores the typed v1 state directly and retains the historical JSON projection.

Package publication is disabled. See [provenance](PROVENANCE.md) before distributing this work.
