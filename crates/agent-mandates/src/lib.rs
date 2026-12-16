//! Deterministic rules for delegated authority and agreement.
//!
//! Import [prelude] for the lifecycle API. The host authenticates callers,
//! supplies current time and authority, and persists changes atomically.
//!
//! # Issue and activate a read mandate
//!
//! ```
//! use agent_mandates::prelude::*;
//! let now = TimePoint::new("ticks", 1);
//! let authority = AuthoritySnapshot::fresh_single("company", "manager", Version(1));
//! let mut registry = Registry::new(now.clone(), Limits::small(), [("company".into(), 100)].into());
//! let mandate = MandateBuilder::new("grant", "company", "manager", "desk",
//!     "Read quotes", TimePoint::new("ticks", 10))
//!     .operations([Operation::Read]).resource("quotes").purpose("evaluate")
//!     .budget(ExecutionBudget(20)).build(&registry, &authority, &now)?;
//! let issuer = CallerId::from("manager");
//! let receipt = registry.apply(&issuer, &authority, &now, "issue", Command::spawn("actor", mandate))?;
//! registry.apply(&issuer, &authority, &now, "activate", receipt.transition(Lifecycle::Active))?;
//! # Ok::<(), Error>(())
//! ```
//!
//! # Integration paths
//!
//! - Decode bounded commands with [decode_detailed]. Journal only new events
//!   from [Registry::apply_with_event] and restore with [Registry::replay].
//! - Check [Registry::authorize] at each use. Serve [InformationSpace::serve_context]
//!   or [InformationSpace::inbox] for the current caller.
//! - Negotiate with [ExchangeBook::open] and [ExchangeBook::apply]. Recheck
//!   [ExchangeBook::current_agreement] before considering a commitment.
//! - Review evidence with [CaseWorkspace] and [InvestigationBook].
//! - Implement [EffectPolicy] and persist [EffectBook::begin_dispatch] before
//!   [EffectBook::validate_dispatch]. Reconcile via [EffectBook::observe].
pub use mandates_contract as contract;
pub use mandates_rules::*;

/// Common lifecycle, delegation and command decoding imports.
pub mod prelude {
    pub use crate::{
        AccessRequest, ApplyError, AuthoritySnapshot, CallerId, Command, DecodeError, Error,
        ExecutionMandate, Lifecycle, Limits, MandateBuilder, Operation, Receipt, Registry,
        RegistryEvent, TimePoint, Version, decode, decode_detailed,
        typed::{DelegationDepth, ExecutionBudget},
    };
}
