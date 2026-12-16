# Agent Mandates

Use Agent Mandates to limit what an agent can do on behalf of a person or organization. A desk can delegate read access to a researcher while retaining the sole authority to propose terms. Each delegation draws from the parent's work budget.

```toml
[dependencies]
agent-mandates = "0.1"
```

Start with `agent_mandates::prelude::*` and the [issue and activation example](https://docs.rs/agent-mandates/). The host authenticates callers, supplies time and authority, persists events and performs external actions.

See the [runnable examples](https://github.com/mitos-systems/agent-mandates/tree/main/crates/agent-mandates/examples) for delegation, disclosure, negotiation, replay and dispatch.

Requires Rust 1.85 or newer. Licensed under MIT or Apache-2.0 at your option.
