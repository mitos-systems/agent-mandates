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
    /// Reserve part of this mandate for a child. The registry rechecks scope,
    /// current authority and available funding when the child actually spawns.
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
