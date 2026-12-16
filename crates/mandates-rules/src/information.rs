//! Governed sources, private human participation, and checked projections.
//!
//! `InformationSpace` is authoritative host state, never a public projection.
//! A host persists it atomically with registry changes and outbound intent. The
//! only model/UI/log/export payloads are the checked projection types below.

use crate::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

mod messaging;
pub(crate) use messaging::*;

/// Trusted host context, constructed after authentication, in the host's
/// authority/dispatch serialization boundary. Not a deserializable credential.
pub struct InformationGate<'a> {
    pub registry: &'a Registry,
    pub authority: &'a AuthoritySnapshot,
    pub now: &'a TimePoint,
}

/// Only the host can establish that a caller is a human representing this person.
/// Issuance authority for an organization alone does not establish human intent.
pub struct AuthenticatedHuman {
    pub caller: CallerId,
    pub principal: PrincipalRef,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SourceRevision {
    pin: Pin,
    resource: ResourceRef,
    policy: ObjectId,
    text: Option<String>,
    dependencies: Vec<Pin>,
    kind: SourceKind,
    at: TimePoint,
}

/// Persist pins, not a copy of a private model prompt. Every serving reprojects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextTicket {
    representative: RepresentativeId,
    purpose: Purpose,
    authority: Vec<MandateBinding>,
    sources: Vec<Pin>,
    policies: BTreeMap<ObjectId, Version>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct InformationRetry {
    caller: CallerId,
    operation: String,
    key: String,
    // No duplicate private text in the retry ledger, including after erasure.
    digest: [u8; 32],
    receipt: InformationReceipt,
}

/// Governed sources, policies and mailboxes. Serve checked projections to readers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InformationSpace {
    #[serde(deserialize_with = "crate::lifecycle::contract_version")]
    contract_version: u32,
    clock: TimePoint,
    limits: InformationLimits,
    policies: BTreeMap<ObjectId, InformationPolicy>,
    sources: BTreeMap<ObjectId, Vec<SourceRevision>>,
    dependents: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
    subscriptions: BTreeMap<ObjectId, BTreeSet<RepresentativeId>>,
    wakes: BTreeSet<RepresentativeId>,
    retries: Vec<InformationRetry>,
    messaging: Messaging,
}

impl std::fmt::Debug for InformationSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InformationSpace")
            .field("governed_contents", &"[redacted]")
            .finish()
    }
}

impl InformationSpace {
    pub fn new(clock: TimePoint, limits: InformationLimits) -> Self {
        Self {
            contract_version: CONTRACT_VERSION,
            clock,
            limits,
            policies: BTreeMap::new(),
            sources: BTreeMap::new(),
            dependents: BTreeMap::new(),
            subscriptions: BTreeMap::new(),
            wakes: BTreeSet::new(),
            retries: Vec::new(),
            messaging: Messaging::default(),
        }
    }

    fn time(&self, gate: &InformationGate<'_>) -> Result<(), Error> {
        if self.contract_version != CONTRACT_VERSION {
            return Err(Error::Invalid);
        }
        gate.registry.time(gate.now)?;
        if self.clock.domain != gate.now.domain || gate.now.value < self.clock.value {
            return Err(Error::Clock);
        }
        if !gate.authority.fresh {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn text(&self, text: &str) -> Result<(), Error> {
        if text.is_empty() || text.len() > self.limits.text_bytes {
            return Err(Error::Limit);
        }
        Ok(())
    }

    fn retry<T: Serialize>(
        &self,
        caller: &CallerId,
        operation: &str,
        key: &str,
        command: &T,
    ) -> Result<([u8; 32], Option<InformationReceipt>), Error> {
        self.text(key)?;
        let bytes = serde_json::to_vec(command).map_err(|_| Error::Invalid)?;
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        if let Some(r) = self
            .retries
            .iter()
            .find(|r| &r.caller == caller && r.operation == operation && r.key == key)
        {
            return if r.digest == digest {
                Ok((digest, Some(r.receipt.clone())))
            } else {
                Err(Error::Conflict)
            };
        }
        if self.retries.len() >= self.limits.receipts {
            return Err(Error::Limit);
        }
        // Cleanup may consume its own reserved slot. Other writes must leave
        // one slot per readable source and unrevoked review.
        if !matches!(operation, "erase" | "revoke_review") {
            self.reserve_cleanup(0)?;
        }
        Ok((digest, None))
    }

    /// Retire all but the newest retry records at a durable host checkpoint.
    pub fn checkpoint_receipts(&mut self, retain: usize) -> usize {
        let count = self.retries.len().saturating_sub(retain);
        self.retries.drain(..count);
        count
    }

    fn reserve_cleanup(&self, additional: usize) -> Result<(), Error> {
        let used = checked_count([self.retries.len(), 1, additional])?;
        let room = self.limits.receipts.checked_sub(used).ok_or(Error::Limit)?;
        if self
            .sources
            .len()
            .saturating_add(self.messaging.review_count())
            <= room
        {
            return Ok(());
        }
        let live = self
            .sources
            .values()
            .filter(|v| v.last().is_some_and(|s| s.text.is_some()))
            .count();
        if checked_count([live, self.messaging.active_reviews()])? > room {
            return Err(Error::Limit);
        }
        Ok(())
    }

    fn record(
        &mut self,
        caller: &CallerId,
        operation: &str,
        key: &str,
        digest: [u8; 32],
        object: Pin,
        now: &TimePoint,
    ) -> InformationReceipt {
        let receipt = InformationReceipt { object };
        self.retries.push(InformationRetry {
            caller: caller.clone(),
            operation: operation.into(),
            key: key.into(),
            digest,
            receipt: receipt.clone(),
        });
        self.clock = now.clone();
        receipt
    }

    fn actor<'a>(
        &self,
        gate: &'a InformationGate<'_>,
        caller: &CallerId,
        id: &RepresentativeId,
    ) -> Result<&'a Representative, Error> {
        let r = gate.registry.representative(id).ok_or(Error::Denied)?;
        if &r.actor != caller {
            return Err(Error::Denied);
        }
        Ok(r)
    }

    fn access(
        gate: &InformationGate<'_>,
        caller: &CallerId,
        id: &RepresentativeId,
        operation: Operation,
        resources: BTreeSet<ResourceRef>,
        recipients: BTreeSet<PrincipalRef>,
        purpose: &Purpose,
    ) -> Result<Vec<MandateBinding>, Error> {
        gate.registry.authorize(
            caller,
            gate.authority,
            gate.now,
            id,
            &AccessRequest {
                operation,
                resources,
                recipients,
                purpose: purpose.clone(),
                amounts: BTreeMap::new(),
            },
        )
    }

    fn head(&self, id: &ObjectId) -> Result<&SourceRevision, Error> {
        self.sources
            .get(id)
            .and_then(|v| v.last())
            .ok_or(Error::Denied)
    }

    fn policy(&self, source: &SourceRevision) -> Result<&InformationPolicy, Error> {
        self.policies.get(&source.policy).ok_or(Error::Denied)
    }

    fn reader(policy: &InformationPolicy, r: &Representative, purpose: &Purpose) -> bool {
        policy.purposes.contains(purpose)
            && match &policy.readers {
                Readers::Principals(p) => p.contains(&r.principal),
                Readers::Representatives(ids) => ids.contains(&r.id),
            }
    }

    /// Walk the dependency closure iteratively with a strict context bound.
    /// Copies cannot hide their governed source or bypass source freshness.
    fn closure(&self, pins: &[Pin]) -> Result<BTreeMap<ObjectId, &SourceRevision>, Error> {
        let mut result = BTreeMap::new();
        let mut todo = pins.to_vec();
        while let Some(pin) = todo.pop() {
            let source = self.head(&pin.id)?;
            if source.pin != pin || source.text.is_none() {
                return Err(Error::Denied);
            }
            if result.contains_key(&pin.id) {
                continue;
            }
            if result.len() >= self.limits.context_sources {
                return Err(Error::Limit);
            }
            result.insert(pin.id, source);
            todo.extend(source.dependencies.iter().cloned());
        }
        Ok(result)
    }

    pub fn put_policy(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        policy: InformationPolicy,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        if !gate.authority.can_issue(&policy.owner, caller) {
            return Err(Error::Denied);
        }
        if self
            .policies
            .get(&policy.pin.id)
            .is_some_and(|old| old.owner != policy.owner)
        {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(caller, "policy", key, &policy)?;
        if let Some(old) = old {
            return Ok(old);
        }
        let expected = self
            .policies
            .get(&policy.pin.id)
            .map(|p| p.pin.version.next())
            .transpose()?
            .unwrap_or(Version(1));
        if policy.pin.version != expected {
            return Err(Error::Stale);
        }
        self.text(&policy.pin.id.0)?;
        let readers = match &policy.readers {
            Readers::Principals(p) => p.len(),
            Readers::Representatives(r) => r.len(),
        };
        let reader_names: Vec<_> = match &policy.readers {
            Readers::Principals(p) => p.iter().map(|id| &id.0).collect(),
            Readers::Representatives(r) => r.iter().map(|id| &id.0).collect(),
        };
        for name in reader_names
            .into_iter()
            .chain(policy.purposes.iter().map(|id| &id.0))
            .chain(policy.disclose_to.iter().map(|id| &id.0))
        {
            self.text(name)?;
        }
        if checked_count([readers, policy.purposes.len(), policy.disclose_to.len()])?
            > self.limits.selector_entries
            || (!self.policies.contains_key(&policy.pin.id)
                && self.policies.len() >= self.limits.policies)
        {
            return Err(Error::Limit);
        }
        let affected: Vec<_> = self
            .sources
            .iter()
            .filter(|(_, history)| history.last().is_some_and(|s| s.policy == policy.pin.id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in affected {
            self.wake(&id);
        }
        let pin = policy.pin.clone();
        self.policies.insert(pin.id.clone(), policy);
        let receipt = self.record(caller, "policy", key, digest, pin, gate.now);
        Ok(receipt)
    }

    pub fn put_source(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        source: SourceWrite,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        let policy = self.policies.get(&source.policy).ok_or(Error::Denied)?;
        if !gate.authority.can_issue(&policy.owner, caller) {
            return Err(Error::Denied);
        }
        if self.sources.contains_key(&source.pin.id) {
            let old = self.head(&source.pin.id)?;
            if self.policy(old)?.owner != policy.owner
                || matches!(old.kind, SourceKind::HumanInteraction { .. })
            {
                return Err(Error::Denied);
            }
        }
        let (digest, old) = self.retry(caller, "source", key, &source)?;
        if let Some(old) = old {
            return Ok(old);
        }
        // A source owner must be entitled to all dependencies; a model cannot
        // copy another owner's secret into a public source to remove its label.
        for dependency in self.closure(&source.dependencies)?.values() {
            if !gate
                .authority
                .can_issue(&self.policy(dependency)?.owner, caller)
            {
                return Err(Error::Denied);
            }
        }
        let revision = SourceRevision {
            pin: source.pin,
            resource: source.resource,
            policy: source.policy,
            text: Some(source.text),
            dependencies: source.dependencies,
            kind: SourceKind::Evidence(source.kind),
            at: gate.now.clone(),
        };
        self.install_source(revision.clone())?;
        let receipt = self.record(caller, "source", key, digest, revision.pin, gate.now);
        Ok(receipt)
    }

    fn install_source(&mut self, source: SourceRevision) -> Result<(), Error> {
        self.text(&source.pin.id.0)?;
        self.text(&source.resource.0)?;
        self.text(source.text.as_deref().ok_or(Error::Invalid)?)?;
        let expected = self
            .sources
            .get(&source.pin.id)
            .and_then(|v| v.last())
            .map(|s| s.pin.version.next())
            .transpose()?
            .unwrap_or(Version(1));
        if source.pin.version != expected {
            return Err(Error::Stale);
        }
        if self
            .sources
            .get(&source.pin.id)
            .map_or(self.sources.len() >= self.limits.sources, |v| {
                v.len() >= self.limits.versions_per_source
            })
        {
            return Err(Error::Limit);
        }
        if source.dependencies.len() > self.limits.context_sources {
            return Err(Error::Limit);
        }
        let closure = self.closure(&source.dependencies)?;
        if closure.contains_key(&source.pin.id) {
            return Err(Error::Invalid);
        }
        let old = self.sources.get(&source.pin.id).and_then(|v| v.last());
        if old.is_none_or(|s| s.text.is_none()) {
            self.reserve_cleanup(1)?;
        }
        if let Some(old) = old {
            for p in &old.dependencies {
                if let Some(children) = self.dependents.get_mut(&p.id) {
                    children.remove(&source.pin.id);
                }
            }
        }
        for p in &source.dependencies {
            self.dependents
                .entry(p.id.clone())
                .or_default()
                .insert(source.pin.id.clone());
        }
        self.wake(&source.pin.id);
        self.sources
            .entry(source.pin.id.clone())
            .or_default()
            .push(source);
        Ok(())
    }

    fn human(
        &self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        representative: &RepresentativeId,
    ) -> Result<(), Error> {
        let r = gate
            .registry
            .representative(representative)
            .ok_or(Error::Denied)?;
        if r.principal != human.principal
            || r.lifecycle.terminal()
            || !gate.authority.can_issue(&human.principal, &human.caller)
        {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Human text is recorded privately, including unsolicited input while the
    /// representative is paused/waiting. Only its current representative can read
    /// it for model work; an agent cannot claim changed human intent.
    pub fn human_input(
        &mut self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        key: &str,
        input: HumanInput,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        self.human(gate, human, &input.representative)?;
        let policy = self.policies.get(&input.policy).ok_or(Error::Denied)?;
        if policy.owner != human.principal
            || policy.readers
                != Readers::Representatives(BTreeSet::from([input.representative.clone()]))
            || !policy.disclose_to.is_empty()
        {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(&human.caller, "human", key, &input)?;
        if let Some(old) = old {
            return Ok(old);
        }
        if let Some(history) = self.sources.get(&input.pin.id) {
            let old = history.last().ok_or(Error::Denied)?;
            if old.policy != input.policy
                || old.resource != input.resource
                || !matches!(&old.kind, SourceKind::HumanInteraction { human: h, .. } if h == &human.caller)
                || !matches!(
                    input.kind,
                    HumanInteractionKind::Correction
                        | HumanInteractionKind::ChangedPreference
                        | HumanInteractionKind::NewEvidence
                )
            {
                return Err(Error::Denied);
            }
        }
        let revision = SourceRevision {
            pin: input.pin,
            resource: input.resource,
            policy: input.policy,
            text: Some(input.text),
            dependencies: Vec::new(),
            kind: SourceKind::HumanInteraction {
                human: human.caller.clone(),
                kind: input.kind,
            },
            at: gate.now.clone(),
        };
        self.install_source(revision.clone())?;
        self.wakes.insert(input.representative);
        let receipt = self.record(&human.caller, "human", key, digest, revision.pin, gate.now);
        Ok(receipt)
    }

    pub fn prepare_context(
        &self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        purpose: &Purpose,
        sources: Vec<Pin>,
    ) -> Result<ContextTicket, Error> {
        self.time(gate)?;
        let r = self.actor(gate, caller, representative)?;
        if sources.len() > self.limits.context_sources {
            return Err(Error::Limit);
        }
        if sources.iter().collect::<BTreeSet<_>>().len() != sources.len() {
            return Err(Error::Invalid);
        }
        let closure = self.closure(&sources).map_err(|_| Error::Denied)?;
        let mut policies = BTreeMap::new();
        let mut resources = BTreeSet::new();
        let mut bytes = 0usize;
        for source in closure.values() {
            let policy = self.policy(source)?;
            if !Self::reader(policy, r, purpose) {
                return Err(Error::Denied);
            }
            bytes = bytes
                .checked_add(source.text.as_ref().ok_or(Error::Denied)?.len())
                .ok_or(Error::Limit)?;
            resources.insert(source.resource.clone());
            policies.insert(policy.pin.id.clone(), policy.pin.version);
        }
        if bytes > self.limits.context_bytes {
            return Err(Error::Limit);
        }
        let authority = Self::access(
            gate,
            caller,
            representative,
            Operation::Read,
            resources,
            BTreeSet::new(),
            purpose,
        )?;
        Ok(ContextTicket {
            representative: representative.clone(),
            purpose: purpose.clone(),
            authority,
            sources,
            policies,
        })
    }

    pub fn serve_context(
        &self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        ticket: &ContextTicket,
    ) -> Result<ContextProjection, Error> {
        let current = self.prepare_context(
            gate,
            caller,
            &ticket.representative,
            &ticket.purpose,
            ticket.sources.clone(),
        )?;
        if &current != ticket {
            return Err(Error::Denied);
        }
        let r = self.actor(gate, caller, &ticket.representative)?;
        let items = ticket
            .sources
            .iter()
            .map(|pin| {
                let source = self.head(&pin.id)?;
                Ok(ContextItem {
                    source: pin.clone(),
                    text: source.text.clone().ok_or(Error::Denied)?,
                    kind: source.kind.clone(),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(ContextProjection {
            representative: r.id.clone(),
            principal: r.principal.clone(),
            purpose: ticket.purpose.clone(),
            items,
        })
    }

    pub fn subscribe(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        ticket: &ContextTicket,
    ) -> Result<(), Error> {
        self.serve_context(gate, caller, ticket)?;
        let closure = self.closure(&ticket.sources)?;
        let count: usize = checked_count(self.subscriptions.values().map(BTreeSet::len))?;
        let extra = closure
            .keys()
            .filter(|id| {
                !self
                    .subscriptions
                    .get(*id)
                    .is_some_and(|v| v.contains(&ticket.representative))
            })
            .count();
        if checked_count([count, extra])? > self.limits.subscriptions {
            return Err(Error::Limit);
        }
        let ids: Vec<_> = closure.keys().cloned().collect();
        for id in ids {
            self.subscriptions
                .entry(id)
                .or_default()
                .insert(ticket.representative.clone());
        }
        self.clock = gate.now.clone();
        Ok(())
    }

    fn wake(&mut self, source: &ObjectId) {
        let mut todo = vec![source.clone()];
        let mut seen = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(reps) = self.subscriptions.get(&id) {
                self.wakes.extend(reps.iter().cloned());
            }
            if let Some(children) = self.dependents.get(&id) {
                todo.extend(children.iter().cloned());
            }
        }
    }

    /// Host scheduler metadata only: contains no private source IDs or text.
    pub fn pending_wakes(&self) -> &BTreeSet<RepresentativeId> {
        &self.wakes
    }

    pub fn personal_history(
        &self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        representative: &RepresentativeId,
        source: &ObjectId,
    ) -> Result<Vec<ContextItem>, Error> {
        self.time(gate)?;
        self.human(gate, human, representative)?;
        let history = self.sources.get(source).ok_or(Error::Denied)?;
        let policy = self.policy(history.last().ok_or(Error::Denied)?)?;
        if policy.owner != human.principal
            || policy.readers != Readers::Representatives(BTreeSet::from([representative.clone()]))
        {
            return Err(Error::Denied);
        }
        let mut result = Vec::new();
        let mut bytes = 0usize;
        for revision in history {
            if !matches!(&revision.kind, SourceKind::HumanInteraction { human: h, .. } if h == &human.caller)
            {
                return Err(Error::Denied);
            }
            if let Some(text) = &revision.text {
                bytes = bytes.checked_add(text.len()).ok_or(Error::Limit)?;
                if bytes > self.limits.context_bytes {
                    return Err(Error::Limit);
                }
                result.push(ContextItem {
                    source: revision.pin.clone(),
                    text: text.clone(),
                    kind: revision.kind.clone(),
                });
            }
        }
        Ok(result)
    }

    pub fn acknowledge_wake(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        purpose: &Purpose,
    ) -> Result<(), Error> {
        self.time(gate)?;
        Self::access(
            gate,
            caller,
            representative,
            Operation::Read,
            BTreeSet::new(),
            BTreeSet::new(),
            purpose,
        )?;
        self.wakes.remove(representative);
        self.clock = gate.now.clone();
        Ok(())
    }

    /// Erase every retained revision, not only its head. Retry receipts contain
    /// hashes, and cached contexts contain pins, so neither retains the text.
    pub fn erase_source(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        pin: Pin,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        let source = self.head(&pin.id)?;
        if !gate
            .authority
            .can_issue(&self.policy(source)?.owner, caller)
        {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(caller, "erase", key, &pin)?;
        if let Some(old) = old {
            return Ok(old);
        }
        if source.pin != pin {
            return Err(Error::Stale);
        }
        if source.text.is_none() {
            self.reserve_cleanup(0)?;
        }
        let next_version = pin.version.next()?;
        let revisions = self.sources.get_mut(&pin.id).ok_or(Error::Denied)?;
        revisions.last_mut().ok_or(Error::Denied)?.pin.version = next_version;
        for revision in revisions {
            revision.text = None;
        }
        self.wake(&pin.id);
        let receipt = self.record(
            caller,
            "erase",
            key,
            digest,
            Pin {
                id: pin.id,
                version: next_version,
            },
            gate.now,
        );
        Ok(receipt)
    }
}
