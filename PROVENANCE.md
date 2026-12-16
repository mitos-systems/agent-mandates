# Source and release status

The initial rules, integration tests and historical JSON fixture were extracted from Coreframe's `crates/coreframe-representatives` at revision `fd8a337042ce132ee85b506637dc54286e484d32`. Coreframe traces the earlier implementation to the Gamebox representation library vendored in Acegoat at revision `7032c29bb8e320967d518fa6f63d63bbf662a27e`.

The standalone workspace separates the contract and reducers, removes the framework fact store, and adds contract generation, typed constructors, strict decoding, replay, conformance examples and bounded models. Tests tied to native Coreframe facts stay with that adapter.

The source workspace declares `UNLICENSED`. This extraction assigns no new license. Before public distribution, confirm rights for the inherited material and choose a license. The Cargo workspace disables publication. The dependency order for a future release is `mandates-contract`, `mandates-rules`, then `agent-mandates`.
