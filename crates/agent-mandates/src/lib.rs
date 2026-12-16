//! Deterministic rules for delegated authority and agreement.
//! Start with [Registry], [InformationSpace], [ExchangeBook] and [EffectBook].
//! The host authenticates callers and supplies time and current authority.
pub use mandates_contract as contract;
pub use mandates_rules::*;
