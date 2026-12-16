//! Domain-specific arguments for constructing v1 requests without interchanging
//! object IDs, revisions, quantities and work budgets. Conversions retain the
//! original JSON scalar representation.
//!
//! ```compile_fail
//! use mandates_contract::typed::*;
//! let evidence = EvidenceId::try_from("evidence").unwrap();
//! let proposal: ProposalId = evidence;
//! ```
use crate::*;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

macro_rules! id {
    ($($name:ident),+) => {$(
        #[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);
        impl TryFrom<String> for $name {
            type Error = Error;
            fn try_from(s:String) -> Result<Self, Error> {
                if s.is_empty() {return Err(Error::Invalid);}
                Ok(Self(s))
            }
        }
        impl TryFrom<&str> for $name {
            type Error = Error;
            fn try_from(s:&str) -> Result<Self, Error> { Self::try_from(s.to_owned()) }
        }
        impl From<$name> for ObjectId {
            fn from(id:$name) -> Self { Self(id.0) }
        }
    )+};
}
id!(
    ConversationId,
    ProposalId,
    AgreementId,
    EvidenceId,
    EffectId
);

macro_rules! revision {
    ($($name:ident),+) => {$(
        #[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
        #[serde(transparent)]
        pub struct $name(NonZeroU64);
        impl TryFrom<u64> for $name {
            type Error = Error;
            fn try_from(value:u64) -> Result<Self, Error> {
                NonZeroU64::new(value).map(Self).ok_or(Error::Invalid)
            }
        }
        impl From<$name> for Version {
            fn from(v:$name) -> Self {Self(v.0.get())}
        }
    )+};
}
revision!(
    ConversationRevision,
    ProposalRevision,
    MandateVersion,
    RepresentativeVersion
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExecutionBudget(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceAmount(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DelegationDepth(pub u16);

impl Command {
    pub fn spend(
        id: RepresentativeId,
        expected: RepresentativeVersion,
        amount: ExecutionBudget,
    ) -> Self {
        Self::Spend {
            id,
            expected: expected.into(),
            amount: amount.0,
        }
    }
}

impl ExecutionMandate {
    /// Draft a child with inherited scope. Narrow it before spawning.
    /// The registry checks current authority and reserves work units at spawn.
    pub fn child(
        &self,
        id: MandateId,
        representative: RepresentativeId,
        issuer: CallerId,
        budget: ExecutionBudget,
        depth: DelegationDepth,
    ) -> Result<Self, Error> {
        if depth.0 >= self.delegation_depth
            || budget.0 > self.budget
            || !self.scope.operations.contains(&Operation::Delegate)
            || self
                .constraints
                .approval_required
                .contains(&Operation::Delegate)
        {
            return Err(Error::Denied);
        }
        Ok(Self {
            id,
            version: Version(1),
            representative,
            issuer,
            budget: budget.0,
            delegation_depth: depth.0,
            parent: Some(MandateBinding {
                id: self.id.clone(),
                version: self.version,
            }),
            ..self.clone()
        })
    }
}

impl AuthorityConstraints {
    pub fn with_ceiling(mut self, resource: ResourceRef, ceiling: ResourceAmount) -> Self {
        self.amount_ceilings.insert(resource, ceiling.0);
        self
    }
}

impl ExchangeRequest {
    pub fn accept(
        session: ConversationId,
        expected: ConversationRevision,
        representative: RepresentativeId,
        mandate: MandateId,
        version: MandateVersion,
        proposal: ProposalId,
        revision: ProposalRevision,
    ) -> Self {
        Self {
            session: session.into(),
            representative,
            mandate: MandateBinding {
                id: mandate,
                version: version.into(),
            },
            command: ExchangeCommand::Accept {
                expected: expected.into(),
                proposal: Pin {
                    id: proposal.into(),
                    version: revision.into(),
                },
            },
        }
    }
}

impl Limits {
    /// Starting bounds for a small registry. Review all fields before use.
    /// Allows 8 live representatives, 32 retained identities and 256 commands.
    pub fn small() -> Self {
        Self {
            active_instances: 8,
            active_per_principal: 8,
            retained_instances: 32,
            command_receipts: 256,
            delegation_depth: 2,
            context_refs: 16,
            text_bytes: 4096,
            scope_entries: 32,
        }
    }
}

impl TimePoint {
    /// Construct a tick in a host-defined clock domain.
    pub fn new(domain: impl Into<ClockDomain>, value: u64) -> Self {
        Self {
            domain: domain.into(),
            value,
        }
    }
}

impl Command {
    /// Bind an actor to a new mandate. Activation is a separate transition.
    pub fn spawn(actor: impl Into<CallerId>, mandate: ExecutionMandate) -> Self {
        Self::Spawn {
            actor: actor.into(),
            mandate: Box::new(mandate),
        }
    }
}

impl Receipt {
    /// Target the representative version returned by this receipt.
    pub fn transition(&self, to: Lifecycle) -> Command {
        Command::Transition {
            id: self.representative.clone(),
            expected: self.version,
            to,
        }
    }
}
