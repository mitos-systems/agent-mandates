use super::*;
use typed::{DelegationDepth, ExecutionBudget};

/// Build a root mandate with explicit scope and no implicit delegation.
/// Use [ExecutionMandate::child] for a delegated mandate.
#[must_use]
pub struct MandateBuilder(ExecutionMandate);

impl MandateBuilder {
    /// Start with empty scope, zero work units and no additional constraints.
    /// [Self::build] takes the issuance version from current host authority.
    pub fn new(
        id: impl Into<MandateId>,
        principal: impl Into<PrincipalRef>,
        issuer: impl Into<CallerId>,
        representative: impl Into<RepresentativeId>,
        objective: impl Into<String>,
        expires_at: TimePoint,
    ) -> Self {
        Self(ExecutionMandate {
            id: id.into(),
            principal: principal.into(),
            issuer: issuer.into(),
            representative: representative.into(),
            objective: objective.into(),
            expires_at,
            version: Version(1),
            issuance_version: Version(0),
            parent: None,
            scope: Scope {
                operations: BTreeSet::new(),
                resources: BTreeSet::new(),
                purposes: BTreeSet::new(),
                recipients: BTreeSet::new(),
            },
            constraints: AuthorityConstraints {
                not_before: 0,
                approval_required: BTreeSet::new(),
                amount_ceilings: BTreeMap::new(),
            },
            budget: 0,
            delegation_depth: 0,
        })
    }

    /// Add permitted operations. Delegation also needs a positive depth.
    pub fn operations(mut self, operations: impl IntoIterator<Item = Operation>) -> Self {
        self.0.scope.operations.extend(operations);
        self
    }

    /// Add one exact resource selector.
    pub fn resource(mut self, resource: impl Into<ResourceRef>) -> Self {
        self.0.scope.resources.insert(resource.into());
        self
    }

    /// Add one permitted recipient principal.
    pub fn recipient(mut self, recipient: impl Into<PrincipalRef>) -> Self {
        self.0.scope.recipients.insert(recipient.into());
        self
    }

    /// Add one permitted purpose.
    pub fn purpose(mut self, purpose: impl Into<Purpose>) -> Self {
        self.0.scope.purposes.insert(purpose.into());
        self
    }

    /// Replace the time, approval and amount constraints.
    pub fn constraints(mut self, constraints: AuthorityConstraints) -> Self {
        self.0.constraints = constraints;
        self
    }

    /// Set the maximum remaining delegation depth.
    pub fn depth(mut self, depth: DelegationDepth) -> Self {
        self.0.delegation_depth = depth.0;
        self
    }

    /// Set requested work units. A successful spawn allocates them.
    pub fn budget(mut self, budget: ExecutionBudget) -> Self {
        self.0.budget = budget.0;
        self
    }

    /// Check authority, time and registry mandate limits without allocating.
    /// Requires at least one operation and purpose. Spawn rechecks authority and time,
    /// then enforces caller identity, uniqueness, funding and capacity.
    pub fn build(
        self,
        registry: &Registry,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
    ) -> Result<ExecutionMandate, Error> {
        let mut mandate = self.0;
        registry.time(now)?;
        if mandate.scope.operations.is_empty()
            || mandate.scope.purposes.is_empty()
            || mandate.principal.0.is_empty()
            || mandate.issuer.0.is_empty()
            || (mandate.delegation_depth > 0
                && !mandate.scope.operations.contains(&Operation::Delegate))
        {
            return Err(Error::Invalid);
        }
        mandate.issuance_version = authority
            .principals
            .get(&mandate.principal)
            .ok_or(Error::Denied)?
            .version;
        registry.validate_mandate(&mandate, authority, now)?;
        Ok(mandate)
    }
}
