# Agent Mandates

Agent Mandates is an embeddable Rust library for agents acting on behalf of people or organizations. It checks delegated authority, controlled disclosure, negotiation, evidence, approval and delivery. All decisions use explicit host inputs. The library performs no network calls, storage operations or scheduling.

A buyer might authorize a desk to negotiate with a supplier. The desk can delegate read access to a researcher and allocate 15 work units from its own 60. The researcher can inspect quotes. Only a representative with the right mandate can propose terms. The host decides what an agreement means and whether to commit resources.

## Try it

Use Rust 1.85 or newer. From the workspace root, run the delegation example.

```sh
cargo run --locked -p agent-mandates --example delegation
```

The reader can inspect quotes and the desk retains 45 work units. Replace `delegation` with any example name below. These examples use synthetic host data and run without external services.

| Example | What it demonstrates |
| --- | --- |
| [delegation](crates/agent-mandates/examples/delegation.rs) | Issue and narrow a grant, activate both representatives and check allowed and denied access |
| [disclosure](crates/agent-mandates/examples/disclosure.rs) | Apply a source policy, send a quote and inspect the buyer’s inbox |
| [negotiation](crates/agent-mandates/examples/negotiation.rs) | Open a session, join, propose terms and collect both acceptances |
| [replay](crates/agent-mandates/examples/replay.rs) | Journal a command once across retries and reconstruct the registry |
| [dispatch](crates/agent-mandates/examples/dispatch.rs) | Reserve capacity, persist dispatch intent and reconcile an uncertain delivery |

## Embed the library

To use the v0.1.0 release directly from GitHub, add this dependency to your manifest.

```toml
[dependencies]
agent-mandates = { git = "https://github.com/mitos-systems/agent-mandates", tag = "v0.1.0" }
```

Start with `use agent_mandates::prelude::*;` for lifecycle commands. The [crate guide](crates/agent-mandates/src/lib.rs) shows a complete issue and activation flow. Run `cargo doc --open -p agent-mandates` to browse the API locally.

`Limits::small()` supplies explicit starting bounds for a small registry. Check them against your workload. `MandateBuilder` starts with no operations, recipients, resources or purposes, zero work units and no delegation. Add the required scope and pass current host data to `build`. A successful spawn allocates work units.

The full API remains available at the crate root. The [typed helpers](crates/mandates-contract/src/typed.rs) distinguish conversation and proposal revisions, work budgets and resource quantities while preserving v1 JSON. The underlying v1 records still accept shared `Pin`, `Version` and integer fields.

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

## Handle failures and retries

- Use `decode_detailed::<Command>(bytes, max_bytes)` during integration. A string in the spend amount field reports `$.Spend.amount`. Missing fields and duplicate keys identify the enclosing object. Details can contain private input, so return only `failure.error` to clients.
- Use `Registry::apply_with_event` for trusted host diagnostics. `ApplyError::KeyConflict` means the caller reused a key for a different payload within an operation. `IdentityConflict` means a representative, actor or mandate is already registered. Map these to v1 codes with `Error::from`.
- Persist the updated registry and each returned `Some(event)` together. A retry returns `None` for the event. Keep the historical authority separately. Persist pledge and spend events from `InvestigationBook::apply_with_event`. See [upgrading investigation books](spec/invariants.md#investigation-accounting-and-upgrade) before loading older snapshots.
- Compare `registry.usage()` with `registry.limits()`. Include `registry.reserved_receipts()` when sizing space for cleanup. A host can call `grow_retention` to raise storage limits without losing retry history. Save a new snapshot as the [replay baseline](spec/invariants.md#atomicity-and-replay) after changing limits.

## Development shells

Run `nix develop` for Rust 1.100, rustfmt, Clippy, cargo-nextest, Python with jsonschema and TLC. To load this shell automatically with direnv, review `.envrc` and run `direnv allow` once.

Use the MSRV shell to check all targets with Rust 1.85. The Miri shell pins a nightly compiler with matching Rust sources. Run the contract tests under Miri, or replace `-p agent-mandates --test contract` with `--workspace` for the full suite.

```sh
nix develop .#msrv -c cargo check --workspace --all-targets --locked
nix develop .#miri -c cargo miri test --locked -p agent-mandates --test contract
```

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

## License

You may use Agent Mandates under either the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE).
