//! Versioned wire types and total transition tables for Agent Mandates.
mod generated;
pub use generated::*;
impl Version {
    pub fn next(self) -> Result<Self, Error> {
        self.0.checked_add(1).map(Self).ok_or(Error::Limit)
    }
}
impl Scope {
    pub fn is_subset_of(&self, parent: &Self) -> bool {
        self.operations.is_subset(&parent.operations)
            && self.resources.is_subset(&parent.resources)
            && self.recipients.is_subset(&parent.recipients)
            && self.purposes.is_subset(&parent.purposes)
    }
}

impl AuthorityConstraints {
    pub fn attenuates(&self, parent: &Self) -> bool {
        self.not_before >= parent.not_before
            && parent.approval_required.is_subset(&self.approval_required)
            && parent.amount_ceilings.iter().all(|(resource, ceiling)| {
                self.amount_ceilings
                    .get(resource)
                    .is_some_and(|c| c <= ceiling)
            })
    }
}

impl ExecutionMandate {
    pub fn permits(&self, request: &AccessRequest) -> bool {
        !self
            .constraints
            .approval_required
            .contains(&request.operation)
            && self.permits_scope(request)
    }

    /// Approval is checked separately only by the exact effect path.
    pub fn permits_scope(&self, request: &AccessRequest) -> bool {
        self.scope.operations.contains(&request.operation)
            && request.resources.is_subset(&self.scope.resources)
            && request.recipients.is_subset(&self.scope.recipients)
            && self.scope.purposes.contains(&request.purpose)
            && request.amounts.iter().all(|(resource, amount)| {
                request.resources.contains(resource)
                    && self
                        .constraints
                        .amount_ceilings
                        .get(resource)
                        .is_none_or(|c| amount <= c)
            })
    }
}

impl Lifecycle {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Cancelled | Self::Expired | Self::Revoked
        )
    }
}

impl Command {
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Spawn { .. } => "spawn",
            Self::Transition { .. } => "transition",
            Self::Revise { .. } => "revise",
            Self::Prepare { .. } => "prepare",
            Self::Spend { .. } => "spend",
        }
    }
}

impl ExchangeCommand {
    pub fn operation(&self) -> ExchangeOperation {
        match self {
            Self::Join { .. } => ExchangeOperation::Join,
            Self::Propose { counter: false, .. } => ExchangeOperation::Propose,
            Self::Propose { counter: true, .. } => ExchangeOperation::Counterpropose,
            Self::Accept { .. } => ExchangeOperation::Accept,
            Self::Reject { .. } => ExchangeOperation::Reject,
            Self::Withdraw { .. } => ExchangeOperation::Withdraw,
            Self::Ask { .. } => ExchangeOperation::Ask,
            Self::Disclose { .. } => ExchangeOperation::Disclose,
            Self::RequestAuthority { .. } => ExchangeOperation::RequestAuthority,
            Self::Publish { operation, .. } => operation.clone(),
        }
    }
}
impl CaseArtifact {
    pub fn pin(&self) -> &Pin {
        match self {
            Self::Evidence(v) => &v.pin,
            Self::Interpretation(v) => &v.pin,
            Self::Constraint(v) => &v.pin,
            Self::Alternative(v) => &v.pin,
            Self::Recommendation(v) => &v.pin,
            Self::Assessment(v) => &v.pin,
            Self::Resolution(v) => &v.pin,
            Self::Investigation(v) => &v.pin,
            Self::Contribution(v) => &v.pin,
            Self::Outcome(v) => &v.pin,
        }
    }
}

fn unique_set<'de, D, T>(d: D) -> Result<std::collections::BTreeSet<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Ord + serde::Deserialize<'de>,
{
    let items = <Vec<T> as serde::Deserialize>::deserialize(d)?;
    let len = items.len();
    let set: std::collections::BTreeSet<_> = items.into_iter().collect();
    if set.len() != len {
        return Err(serde::de::Error::custom("duplicate set member"));
    }
    Ok(set)
}

mod decode;
pub use decode::{DecodeError, decode, decode_detailed};
pub mod typed;
