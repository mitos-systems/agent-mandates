mod builder;
use crate::*;
pub use builder::MandateBuilder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedCommand {
    caller: CallerId,
    key: String,
    command: Command,
    receipt: Receipt,
}

/// Trusted host diagnostics for [Registry::apply_with_event]. Send only the
/// stable [Error] to clients. These details can reveal registry occupancy.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ApplyError {
    #[error("request key already used for a different payload by this caller and operation")]
    KeyConflict,
    #[error("representative, mandate or actor already registered")]
    IdentityConflict,
    #[error("command receipt storage is full")]
    ReceiptCapacity,
    #[error("retained representative storage is full")]
    RetainedCapacity,
    #[error("active representative limit reached for this registry or principal")]
    ActiveCapacity,
    #[error("insufficient available work units")]
    InsufficientBudget,
    #[error("request key is empty or exceeds the registry text limit")]
    InvalidKey,
    #[error(transparent)]
    Rejected(#[from] Error),
}

impl From<ApplyError> for Error {
    fn from(error: ApplyError) -> Self {
        match error {
            ApplyError::KeyConflict | ApplyError::IdentityConflict => Self::Conflict,
            ApplyError::ReceiptCapacity
            | ApplyError::RetainedCapacity
            | ApplyError::ActiveCapacity
            | ApplyError::InsufficientBudget => Self::Limit,
            ApplyError::InvalidKey => Self::Invalid,
            ApplyError::Rejected(error) => error,
        }
    }
}

/// Current host storage usage. Terminal representatives still occupy retained slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegistryUsage {
    /// Nonterminal representatives, including created and paused instances.
    pub active_instances: usize,
    /// All retained representatives.
    pub retained_instances: usize,
    /// Successful commands excluding retries.
    pub command_receipts: usize,
}

/// Authoritative state only. Serializing this is a host backup, not a client
/// projection. Hosts must atomically persist the returned state and receipts.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    #[serde(deserialize_with = "contract_version")]
    contract_version: u32,
    clock: TimePoint,
    limits: Limits,
    principals: BTreeMap<PrincipalRef, PrincipalBudget>,
    representatives: BTreeMap<RepresentativeId, Representative>,
    commands: Vec<RecordedCommand>,
}

impl Registry {
    /// Funding comes from the host's authoritative principal ledger, never a
    /// caller-supplied spawn budget. This does not reserve domain resources.
    pub fn new(clock: TimePoint, limits: Limits, funding: BTreeMap<PrincipalRef, u64>) -> Self {
        Self {
            contract_version: CONTRACT_VERSION,
            clock,
            limits,
            principals: funding
                .into_iter()
                .map(|(p, available)| {
                    (
                        p,
                        PrincipalBudget {
                            available,
                            spent: 0,
                        },
                    )
                })
                .collect(),
            representatives: BTreeMap::new(),
            commands: Vec::new(),
        }
    }

    /// Configured capacity bounds, including the hard receipt limit.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Host-only occupancy for admission planning. Allow a terminal command
    /// for each active representative when budgeting remaining receipts.
    pub fn usage(&self) -> RegistryUsage {
        RegistryUsage {
            active_instances: self
                .representatives
                .values()
                .filter(|r| !r.lifecycle.terminal())
                .count(),
            retained_instances: self.representatives.len(),
            command_receipts: self.commands.len(),
        }
    }

    /// Raise absolute storage bounds without evicting identities or retry history.
    /// Host configuration only. Persist a new snapshot as the replay baseline
    /// before accepting further commands. Decreasing either limit fails atomically.
    pub fn grow_retention(
        &mut self,
        retained_instances: usize,
        command_receipts: usize,
    ) -> Result<(), Error> {
        if retained_instances < self.limits.retained_instances
            || command_receipts < self.limits.command_receipts
        {
            return Err(Error::Invalid);
        }
        self.limits.retained_instances = retained_instances;
        self.limits.command_receipts = command_receipts;
        Ok(())
    }

    /// Host-only access for persistence/adapters. User views require checked projections.
    pub fn representative(&self, id: &RepresentativeId) -> Option<&Representative> {
        self.representatives.get(id)
    }

    pub fn principal_budget(&self, principal: &PrincipalRef) -> Option<&PrincipalBudget> {
        self.principals.get(principal)
    }

    pub(crate) fn time(&self, now: &TimePoint) -> Result<(), Error> {
        if self.contract_version != CONTRACT_VERSION {
            return Err(Error::Invalid);
        }
        if now.domain != self.clock.domain || now.value < self.clock.value {
            return Err(Error::Clock);
        }
        Ok(())
    }

    /// Pure all-or-nothing transition. On error even the clock and idempotency
    /// ledger remain unchanged. Caller identity comes from authenticated transport.
    pub fn apply(
        &mut self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        key: &str,
        command: Command,
    ) -> Result<Receipt, Error> {
        Ok(self.apply_inner(caller, authority, now, key, command)?.0)
    }

    /// Apply one command and return its receipt plus a journal event on first success.
    /// A retry returns the original receipt and `None`. Persist new events together
    /// with state and retain the historical authority separately for [Self::replay].
    pub fn apply_with_event(
        &mut self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        key: &str,
        command: Command,
    ) -> Result<(Receipt, Option<RegistryEvent>), ApplyError> {
        let (receipt, applied) = self.apply_inner(caller, authority, now, key, command.clone())?;
        let event = applied.then(|| RegistryEvent {
            contract_version: CONTRACT_VERSION,
            caller: caller.clone(),
            at: now.clone(),
            key: key.to_owned(),
            command,
            receipt: receipt.clone(),
        });
        Ok((receipt, event))
    }

    fn apply_inner(
        &mut self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        key: &str,
        command: Command,
    ) -> Result<(Receipt, bool), ApplyError> {
        self.time(now)?;
        if key.is_empty() || key.len() > self.limits.text_bytes {
            return Err(ApplyError::InvalidKey);
        }
        if let Some(old) = self.commands.iter().find(|r| {
            &r.caller == caller && r.key == key && r.command.operation() == command.operation()
        }) {
            return if old.command == command {
                Ok((old.receipt.clone(), false))
            } else {
                Err(ApplyError::KeyConflict)
            };
        }
        if self.commands.len() >= self.limits.command_receipts {
            return Err(ApplyError::ReceiptCapacity);
        }
        // Stage only the mutable state. Execution never edits prior receipts,
        // so even a long journal can stay in place until all checks succeed.
        let mut next = Self {
            contract_version: self.contract_version,
            clock: self.clock.clone(),
            limits: self.limits.clone(),
            principals: self.principals.clone(),
            representatives: self.representatives.clone(),
            commands: Vec::new(),
        };
        let receipt = next.execute(caller, authority, now, &command)?;
        next.clock = now.clone();
        next.commands = std::mem::take(&mut self.commands);
        next.commands.push(RecordedCommand {
            caller: caller.clone(),
            key: key.into(),
            command,
            receipt: receipt.clone(),
        });
        *self = next;
        Ok((receipt, true))
    }

    /// Rebuild a new journal suffix against independently supplied historical
    /// authority snapshots. Each event must account for exactly one new receipt.
    /// The original state survives any rejected or inconsistent history.
    pub fn replay<'a>(
        &self,
        events: impl IntoIterator<Item = (&'a RegistryEvent, &'a AuthoritySnapshot)>,
    ) -> Result<Self, Error> {
        let mut next = self.clone();
        for (event, authority) in events {
            if event.contract_version != CONTRACT_VERSION {
                return Err(Error::Invalid);
            }
            let (actual, applied) = next.apply_inner(
                &event.caller,
                authority,
                &event.at,
                &event.key,
                event.command.clone(),
            )?;
            if !applied || actual != event.receipt {
                return Err(Error::Conflict);
            }
        }
        Ok(next)
    }

    fn controlled(
        &self,
        id: &RepresentativeId,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        expected: Version,
        allow_actor: bool,
    ) -> Result<&Representative, Error> {
        let r = self.representatives.get(id).ok_or(Error::Denied)?;
        if !authority.fresh
            || !(authority.can_issue(&r.principal, caller) || (allow_actor && &r.actor == caller))
        {
            return Err(Error::Denied);
        }
        if r.version != expected {
            return Err(Error::Stale);
        }
        if r.lifecycle.terminal() {
            return Err(Error::Denied);
        }
        Ok(r)
    }

    fn validate_mandate(
        &self,
        m: &ExecutionMandate,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
    ) -> Result<(), Error> {
        if !authority.current(m) {
            return Err(Error::Denied);
        }
        if m.id.0.is_empty()
            || m.representative.0.is_empty()
            || m.objective.is_empty()
            || m.objective.len() > self.limits.text_bytes
            || m.id.0.len() > self.limits.text_bytes
            || m.representative.0.len() > self.limits.text_bytes
            || m.delegation_depth > self.limits.delegation_depth
            || m.version.0 == 0
            || m.constraints.not_before >= m.expires_at.value
        {
            return Err(Error::Invalid);
        }
        if m.expires_at.domain != now.domain {
            return Err(Error::Clock);
        }
        if m.expires_at.value <= now.value {
            return Err(Error::Denied);
        }
        let count = checked_count([
            m.scope.resources.len(),
            m.scope.recipients.len(),
            m.scope.purposes.len(),
            m.constraints.amount_ceilings.len(),
        ])?;
        if count > self.limits.scope_entries {
            return Err(Error::Limit);
        }
        if m.scope
            .resources
            .iter()
            .map(|x| &x.0)
            .chain(m.scope.recipients.iter().map(|x| &x.0))
            .chain(m.scope.purposes.iter().map(|x| &x.0))
            .chain(m.constraints.amount_ceilings.keys().map(|x| &x.0))
            .any(|x| x.is_empty() || x.len() > self.limits.text_bytes)
        {
            return Err(Error::Invalid);
        }
        if let Some(binding) = &m.parent {
            let parent = self.by_mandate(&binding.id)?;
            if parent.id == m.representative || parent.mandate.id == m.id {
                return Err(Error::Invalid);
            }
            self.chain(&parent.id, authority, now, true)?;
            if parent.mandate.version != binding.version {
                return Err(Error::Stale);
            }
            if parent.principal != m.principal
                || !parent
                    .mandate
                    .scope
                    .operations
                    .contains(&Operation::Delegate)
                || parent
                    .mandate
                    .constraints
                    .approval_required
                    .contains(&Operation::Delegate)
                || !m.scope.is_subset_of(&parent.mandate.scope)
                || !m.constraints.attenuates(&parent.mandate.constraints)
                || m.expires_at.value > parent.mandate.expires_at.value
                || m.delegation_depth >= parent.mandate.delegation_depth
            {
                return Err(Error::Denied);
            }
            // Also reject cycles in revisions, independently of depth arithmetic.
            if self
                .chain(&parent.id, authority, now, true)?
                .iter()
                .any(|b| b.id == m.id)
            {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }

    fn by_mandate(&self, id: &MandateId) -> Result<&Representative, Error> {
        self.representatives
            .values()
            .find(|r| &r.mandate.id == id)
            .ok_or(Error::Denied)
    }

    pub(crate) fn chain(
        &self,
        id: &RepresentativeId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        require_active: bool,
    ) -> Result<Vec<MandateBinding>, Error> {
        self.time(now)?;
        let mut r = self.representatives.get(id).ok_or(Error::Denied)?;
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        loop {
            if !seen.insert(r.id.clone())
                || seen.len() > usize::from(self.limits.delegation_depth).saturating_add(1)
            {
                return Err(Error::Denied);
            }
            if r.lifecycle.terminal()
                || (require_active && r.lifecycle != Lifecycle::Active)
                || !authority.current(&r.mandate)
                || r.mandate.expires_at.domain != now.domain
                || now.value >= r.mandate.expires_at.value
                || now.value < r.mandate.constraints.not_before
            {
                return Err(Error::Denied);
            }
            result.push(MandateBinding {
                id: r.mandate.id.clone(),
                version: r.mandate.version,
            });
            match &r.mandate.parent {
                None => return Ok(result),
                Some(parent) => {
                    r = self.by_mandate(&parent.id)?;
                    if r.mandate.version != parent.version {
                        return Err(Error::Stale);
                    }
                    // An inactive ancestor also blocks activation of a child.
                    if r.lifecycle != Lifecycle::Active {
                        return Err(Error::Denied);
                    }
                }
            }
        }
    }

    /// Recheck immediately before every read, tool/model call, disclosure and
    /// effect, inside the host's serialized boundary. A prior Ok is not a token.
    pub fn authorize(
        &self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        id: &RepresentativeId,
        request: &AccessRequest,
    ) -> Result<Vec<MandateBinding>, Error> {
        let r = self.representatives.get(id).ok_or(Error::Denied)?;
        if &r.actor != caller {
            return Err(Error::Denied);
        }
        let chain = self.chain(id, authority, now, true)?;
        for binding in &chain {
            if !self.by_mandate(&binding.id)?.mandate.permits(request) {
                return Err(Error::Denied);
            }
        }
        Ok(chain)
    }

    pub fn validate_prepared(
        &self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        id: &RepresentativeId,
        current_context: &BTreeMap<ObjectId, Version>,
    ) -> Result<&PreparedWork, Error> {
        let r = self.representatives.get(id).ok_or(Error::Denied)?;
        if &r.actor != caller {
            return Err(Error::Denied);
        }
        let chain = self.chain(id, authority, now, true)?;
        let work = r.prepared.as_ref().ok_or(Error::Stale)?;
        if work.representative_version != r.version
            || work.authority_chain != chain
            || &work.context != current_context
        {
            return Err(Error::Stale);
        }
        Ok(work)
    }

    /// Only the effect module may separate scope checks from exact approval.
    pub(crate) fn effect_authority(
        &self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        id: &RepresentativeId,
        request: &AccessRequest,
    ) -> Result<(Vec<MandateBinding>, bool), Error> {
        if !matches!(request.operation, Operation::Commit | Operation::Dispatch)
            || self.representative(id).is_none_or(|r| &r.actor != caller)
        {
            return Err(Error::Denied);
        }
        let chain = self.chain(id, authority, now, true)?;
        let mut approval = false;
        for binding in &chain {
            let mandate = &self.by_mandate(&binding.id)?.mandate;
            if !mandate.permits_scope(request) {
                return Err(Error::Denied);
            }
            approval |= mandate
                .constraints
                .approval_required
                .contains(&request.operation);
        }
        Ok((chain, approval))
    }

    fn execute(
        &mut self,
        caller: &CallerId,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        command: &Command,
    ) -> Result<Receipt, ApplyError> {
        let mut affected = Vec::new();
        let id = match command {
            Command::Spawn { actor, mandate: m } => {
                if &m.issuer != caller {
                    return Err(Error::Denied.into());
                }
                if !authority.can_issue(&m.principal, caller) {
                    let binding = m.parent.as_ref().ok_or(Error::Denied)?;
                    if &self.by_mandate(&binding.id)?.actor != caller {
                        return Err(Error::Denied.into());
                    }
                }
                self.validate_mandate(m, authority, now)?;
                if m.version != Version(1)
                    || actor.0.is_empty()
                    || actor.0.len() > self.limits.text_bytes
                {
                    return Err(Error::Invalid.into());
                }
                if self.representatives.contains_key(&m.representative)
                    || self
                        .representatives
                        .values()
                        .any(|r| r.mandate.id == m.id || &r.actor == actor)
                {
                    return Err(ApplyError::IdentityConflict);
                }
                let active: Vec<_> = self
                    .representatives
                    .values()
                    .filter(|r| !r.lifecycle.terminal())
                    .collect();
                if active.len() >= self.limits.active_instances
                    || active.iter().filter(|r| r.principal == m.principal).count()
                        >= self.limits.active_per_principal
                {
                    return Err(ApplyError::ActiveCapacity);
                }
                if self.representatives.len() >= self.limits.retained_instances {
                    return Err(ApplyError::RetainedCapacity);
                }
                if let Some(parent) = &m.parent {
                    let parent_id = self.by_mandate(&parent.id)?.id.clone();
                    let parent = self
                        .representatives
                        .get_mut(&parent_id)
                        .ok_or(Error::Denied)?;
                    parent.available_budget = parent
                        .available_budget
                        .checked_sub(m.budget)
                        .ok_or(ApplyError::InsufficientBudget)?;
                    parent.version = parent.version.next()?;
                    parent.prepared = None;
                    affected.push(parent_id);
                } else {
                    let principal = self.principals.get_mut(&m.principal).ok_or(Error::Denied)?;
                    principal.available = principal
                        .available
                        .checked_sub(m.budget)
                        .ok_or(ApplyError::InsufficientBudget)?;
                }
                self.representatives.insert(
                    m.representative.clone(),
                    Representative {
                        id: m.representative.clone(),
                        actor: actor.clone(),
                        principal: m.principal.clone(),
                        mandate: *m.clone(),
                        version: Version(1),
                        lifecycle: Lifecycle::Created,
                        available_budget: m.budget,
                        spent: 0,
                        prepared: None,
                    },
                );
                m.representative.clone()
            }
            Command::Transition { id, expected, to } => {
                let r = self.controlled(id, caller, authority, *expected, false)?;
                let target = r.lifecycle.step(*to)?;
                if target == Lifecycle::Expired && now.value < r.mandate.expires_at.value {
                    return Err(Error::Invalid.into());
                }
                if !target.terminal() {
                    self.chain(id, authority, now, false)?;
                }
                if target.terminal() {
                    affected = self.finish_tree(id, target)?;
                } else {
                    let r = self.representatives.get_mut(id).ok_or(Error::Denied)?;
                    r.lifecycle = target;
                    r.version = r.version.next()?;
                    r.prepared = None;
                }
                id.clone()
            }
            Command::Revise {
                id,
                expected,
                mandate: m,
            } => {
                let r = self.controlled(id, caller, authority, *expected, false)?;
                if m.id != r.mandate.id
                    || &m.representative != id
                    || m.principal != r.principal
                    || m.budget != r.mandate.budget
                    || m.version != r.mandate.version.next()?
                    || m.parent.as_ref().map(|p| &p.id) != r.mandate.parent.as_ref().map(|p| &p.id)
                    || &m.issuer != caller
                {
                    return Err(Error::Invalid.into());
                }
                self.validate_mandate(m, authority, now)?;
                let r = self.representatives.get_mut(id).ok_or(Error::Denied)?;
                r.mandate = *m.clone();
                r.version = r.version.next()?;
                r.prepared = None;
                id.clone()
            }
            Command::Prepare {
                id,
                expected,
                work,
                context,
            } => {
                self.controlled(id, caller, authority, *expected, true)?;
                let chain = self.chain(id, authority, now, true)?;
                if context.len() > self.limits.context_refs
                    || work.0.len() > self.limits.text_bytes
                    || context.keys().any(|x| x.0.len() > self.limits.text_bytes)
                {
                    return Err(Error::Limit.into());
                }
                let r = self.representatives.get_mut(id).ok_or(Error::Denied)?;
                r.version = r.version.next()?;
                r.prepared = Some(PreparedWork {
                    id: work.clone(),
                    representative_version: r.version,
                    authority_chain: chain,
                    context: context.clone(),
                });
                id.clone()
            }
            Command::Spend {
                id,
                expected,
                amount,
            } => {
                self.controlled(id, caller, authority, *expected, true)?;
                self.chain(id, authority, now, true)?;
                let r = self.representatives.get_mut(id).ok_or(Error::Denied)?;
                r.available_budget = r
                    .available_budget
                    .checked_sub(*amount)
                    .ok_or(ApplyError::InsufficientBudget)?;
                r.spent = r.spent.checked_add(*amount).ok_or(Error::Limit)?;
                r.version = r.version.next()?;
                r.prepared = None;
                let p = self.principals.get_mut(&r.principal).ok_or(Error::Denied)?;
                p.spent = p.spent.checked_add(*amount).ok_or(Error::Limit)?;
                id.clone()
            }
        };
        if !affected.contains(&id) {
            affected.push(id.clone());
        }
        Ok(Receipt {
            version: self.representatives.get(&id).ok_or(Error::Denied)?.version,
            representative: id,
            affected,
        })
    }

    fn finish_tree(
        &mut self,
        root: &RepresentativeId,
        to: Lifecycle,
    ) -> Result<Vec<RepresentativeId>, Error> {
        let r = self.representatives.get(root).ok_or(Error::Denied)?.clone();
        let mut ids = BTreeSet::from([root.clone()]);
        // Bounded by retained_instances; descendants are discovered by lineage,
        // regardless of stale parent versions or whether cleanup ran previously.
        loop {
            let before = ids.len();
            let mandates: BTreeSet<_> = ids
                .iter()
                .filter_map(|id| self.representatives.get(id).map(|r| &r.mandate.id))
                .collect();
            let children: Vec<_> = self
                .representatives
                .values()
                .filter(|r| {
                    !r.lifecycle.terminal()
                        && r.mandate
                            .parent
                            .as_ref()
                            .is_some_and(|p| mandates.contains(&p.id))
                })
                .map(|r| r.id.clone())
                .collect();
            ids.extend(children);
            if before == ids.len() {
                break;
            }
        }
        let mut returned = 0u64;
        for id in &ids {
            let child = self.representatives.get_mut(id).ok_or(Error::Denied)?;
            returned = returned
                .checked_add(child.available_budget)
                .ok_or(Error::Limit)?;
            child.available_budget = 0;
            child.lifecycle = child.lifecycle.step(if id == root {
                to
            } else if to == Lifecycle::Revoked {
                Lifecycle::Revoked
            } else {
                Lifecycle::Cancelled
            })?;
            child.version = child.version.next()?;
            child.prepared = None;
        }
        if let Some(binding) = &r.mandate.parent {
            let parent_id = self.by_mandate(&binding.id)?.id.clone();
            let parent = self
                .representatives
                .get_mut(&parent_id)
                .ok_or(Error::Denied)?;
            parent.available_budget = parent
                .available_budget
                .checked_add(returned)
                .ok_or(Error::Limit)?;
            parent.version = parent.version.next()?;
            parent.prepared = None;
            ids.insert(parent_id);
        } else {
            let p = self.principals.get_mut(&r.principal).ok_or(Error::Denied)?;
            p.available = p.available.checked_add(returned).ok_or(Error::Limit)?;
        }
        Ok(ids.into_iter().collect())
    }
}

pub(crate) fn contract_version<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let version = u32::deserialize(d)?;
    if version != CONTRACT_VERSION {
        return Err(serde::de::Error::custom("unsupported contract version"));
    }
    Ok(version)
}
impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("representatives", &self.representatives.len())
            .finish_non_exhaustive()
    }
}
