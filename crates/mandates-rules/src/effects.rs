//! Exact effects and principal-level reservations. The host serializes these
//! transitions, persistence, authority changes and the final connector call.
use crate::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Non-wire policy port. Implementations must revalidate the basis, evidence,
/// disclosure permissions and application commitment class on every call.
/// Unsupported multi-authority atomic settlement must return Denied.
pub trait EffectPolicy {
    fn resolve(&self, representative: &RepresentativeId, basis: &Pin)
    -> Result<EffectTerms, Error>;
}

/// Host inputs for rechecking authority and resolving exact effect terms.
pub struct EffectGate<'a> {
    pub registry: &'a Registry,
    pub authority: &'a AuthoritySnapshot,
    pub now: &'a TimePoint,
    pub policy: &'a dyn EffectPolicy,
}

/// Host connector output, never deserialize an agent's delivery claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Succeeded {
        receipt: Pin,
    },
    /// The connector guarantees that no effect occurred and none remains pending.
    Failed {
        receipt: Pin,
    },
    Unknown,
}

/// Connector result for the original dispatch key, including reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryObservation {
    pub connector: Pin,
    pub dispatch_key: String,
    pub outcome: DeliveryOutcome,
}

/// Trusted backup only. Payloads may be private and Debug is redacted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectBook {
    clock: TimePoint,
    limit: usize,
    payload_bytes: usize,
    funding: BTreeMap<PrincipalRef, BTreeMap<ResourceRef, u64>>,
    entries: BTreeMap<ObjectId, EffectRecord>,
}

impl std::fmt::Debug for EffectBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectBook")
            .field("records", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl EffectBook {
    pub fn new(
        clock: TimePoint,
        limit: usize,
        payload_bytes: usize,
        funding: BTreeMap<PrincipalRef, BTreeMap<ResourceRef, u64>>,
    ) -> Self {
        Self {
            clock,
            limit,
            payload_bytes,
            funding,
            entries: BTreeMap::new(),
        }
    }

    fn time(&self, now: &TimePoint) -> Result<(), Error> {
        if now.domain != self.clock.domain || now.value < self.clock.value {
            Err(Error::Clock)
        } else {
            Ok(())
        }
    }

    fn check(
        &self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        record: &EffectRecord,
        operation: Operation,
    ) -> Result<bool, Error> {
        self.time(gate.now)?;
        if record.terms.expires_at.domain != gate.now.domain {
            return Err(Error::Clock);
        }
        if record.terms.expires_at.value <= gate.now.value {
            return Err(Error::Stale);
        }
        if gate
            .policy
            .resolve(&record.terms.representative, &record.terms.basis)?
            != record.terms
        {
            return Err(Error::Stale);
        }
        let (chain, approval) = gate.registry.effect_authority(
            caller,
            gate.authority,
            gate.now,
            &record.terms.representative,
            &AccessRequest {
                operation,
                resources: record.terms.resources.clone(),
                recipients: record.terms.recipients.clone(),
                purpose: record.terms.purpose.clone(),
                amounts: record.terms.amounts.clone(),
            },
        )?;
        if chain != record.action.authority {
            return Err(Error::Stale);
        }
        Ok(approval)
    }

    fn review_for(
        &self,
        gate: &EffectGate<'_>,
        record: &EffectRecord,
    ) -> Result<EffectReview, Error> {
        let representative = gate
            .registry
            .representative(&record.terms.representative)
            .ok_or(Error::Denied)?;
        self.check(gate, &representative.actor, record, Operation::Commit)?;
        self.check(gate, &representative.actor, record, Operation::Dispatch)?;
        Ok(EffectReview {
            action: record.action.pin.clone(),
            principal: record.principal.clone(),
            terms: record.terms.clone(),
            authority: record.action.authority.clone(),
            issuance_version: representative.mandate.issuance_version,
        })
    }

    fn check_approval(
        &self,
        gate: &EffectGate<'_>,
        record: &EffectRecord,
        required: bool,
    ) -> Result<(), Error> {
        if !required {
            return Ok(());
        }
        let approval = record.approval.as_ref().ok_or(Error::Denied)?;
        // Action state revisions do not change the exact reviewed payload.
        let mut review = self.review_for(gate, record)?;
        review.action = approval.review.action.clone();
        if !gate.authority.can_issue(&record.principal, &approval.human)
            || approval.review != review
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    pub fn plan(
        &mut self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        key: &str,
        basis: &Pin,
    ) -> Result<EffectRecord, Error> {
        self.time(gate.now)?;
        if key.is_empty() || key.len() > self.payload_bytes {
            return Err(Error::Invalid);
        }
        let id = ObjectId(format!(
            "effect-{:x}",
            Sha256::digest(
                serde_json::to_vec(&(caller, representative, key)).map_err(|_| Error::Invalid)?
            )
        ));
        if let Some(old) = self.entries.get(&id) {
            if old.terms.basis != *basis {
                return Err(Error::Conflict);
            }
            return self.project(gate, caller, &id);
        }
        if self.entries.len() >= self.limit {
            return Err(Error::Limit);
        }
        let terms = gate.policy.resolve(representative, basis)?;
        if terms.representative != *representative
            || terms.basis != *basis
            || terms.payload.trim().is_empty()
            || serde_json::to_vec(&terms)
                .map_err(|_| Error::Invalid)?
                .len()
                > self.payload_bytes
            || terms
                .amounts
                .iter()
                .any(|(r, n)| *n == 0 || !terms.resources.contains(r))
        {
            return Err(Error::Invalid);
        }
        let request = AccessRequest {
            operation: Operation::Commit,
            resources: terms.resources.clone(),
            recipients: terms.recipients.clone(),
            purpose: terms.purpose.clone(),
            amounts: terms.amounts.clone(),
        };
        let (authority, _) = gate.registry.effect_authority(
            caller,
            gate.authority,
            gate.now,
            representative,
            &request,
        )?;
        let record = EffectRecord {
            principal: gate
                .registry
                .representative(representative)
                .ok_or(Error::Denied)?
                .principal
                .clone(),
            action: ActionRecord {
                pin: Pin {
                    id: id.clone(),
                    version: Version(1),
                },
                authorizing_record: basis.clone(),
                authority,
                payload: terms.payload_version.clone(),
                dependencies: terms.dependencies.clone(),
                reservations: vec![],
                state: ActionState::Planned,
                dispatch_key: id.0.clone(),
                attempts: 0,
                provider_receipt: None,
                review_required: vec![],
            },
            terms,
            approval: None,
            committed: false,
        };
        self.review_for(gate, &record)?;
        self.entries.insert(id, record.clone());
        self.clock = gate.now.clone();
        Ok(record)
    }

    pub fn review(
        &self,
        gate: &EffectGate<'_>,
        human: &AuthenticatedHuman,
        id: &ObjectId,
    ) -> Result<EffectReview, Error> {
        let record = self.entries.get(id).ok_or(Error::Denied)?;
        if human.principal != record.principal
            || !gate.authority.can_issue(&human.principal, &human.caller)
        {
            return Err(Error::Denied);
        }
        self.review_for(gate, record)
    }

    pub fn approve(
        &mut self,
        gate: &EffectGate<'_>,
        human: &AuthenticatedHuman,
        review: EffectReview,
    ) -> Result<(), Error> {
        if self.review(gate, human, &review.action.id)? != review {
            return Err(Error::Stale);
        }
        let record = self
            .entries
            .get_mut(&review.action.id)
            .ok_or(Error::Denied)?;
        // Dispatch-only approval can arrive after the reservation. Never
        // replace the approval on which a commitment was made.
        if record.action.state != ActionState::Planned
            && !(record.action.state == ActionState::Authorized && record.approval.is_none())
        {
            return Err(Error::Invalid);
        }
        record.approval = Some(EffectApproval {
            human: human.caller.clone(),
            review,
            at: gate.now.clone(),
        });
        self.clock = gate.now.clone();
        Ok(())
    }

    /// Aggregate reservations across every representative of a principal.
    pub fn available(
        &self,
        principal: &PrincipalRef,
        resource: &ResourceRef,
    ) -> Result<u64, Error> {
        let total = self
            .funding
            .get(principal)
            .and_then(|f| f.get(resource))
            .ok_or(Error::Denied)?;
        let used = self
            .entries
            .values()
            .filter(|r| {
                &r.principal == principal
                    && r.committed
                    && !matches!(r.action.state, ActionState::Failed | ActionState::Cancelled)
            })
            .try_fold(0u64, |sum, r| {
                sum.checked_add(*r.terms.amounts.get(resource).unwrap_or(&0))
                    .ok_or(Error::Limit)
            })?;
        total.checked_sub(used).ok_or(Error::Limit)
    }

    /// Atomically creates the local reservation and outbox-ready intent in memory.
    /// Hosts must persist this with their application commitment in one transaction.
    pub fn commit(
        &mut self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        expected: &Pin,
    ) -> Result<EffectRecord, Error> {
        let mut record = self.exact(expected)?.clone();
        let next = record.action.state.step(ActionEvent::Commit)?;
        let required = self.check(gate, caller, &record, Operation::Commit)?;
        self.check_approval(gate, &record, required)?;
        for (resource, amount) in &record.terms.amounts {
            if self.available(&record.principal, resource)? < *amount {
                return Err(Error::Limit);
            }
        }
        record.action.reservations = record
            .terms
            .amounts
            .keys()
            .map(|resource| Pin {
                id: ObjectId(format!(
                    "reservation-{:x}",
                    Sha256::digest(
                        serde_json::to_vec(&(&record.action.pin.id, resource))
                            .expect("serializable IDs")
                    )
                )),
                version: Version(1),
            })
            .collect();
        record.committed = true;
        record.action.state = next;
        self.save(gate.now, record)
    }

    /// Persist before any connector call. A recovered Dispatching record must
    /// be looked up, never blindly sent again.
    pub fn begin_dispatch(
        &mut self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        expected: &Pin,
    ) -> Result<EffectRecord, Error> {
        let mut record = self.exact(expected)?.clone();
        let next = record.action.state.step(ActionEvent::Dispatch)?;
        self.dispatch_check(gate, caller, &record)?;
        record.action.state = next;
        record.action.attempts = 1;
        self.save(gate.now, record)
    }

    fn dispatch_check(
        &self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        record: &EffectRecord,
    ) -> Result<(), Error> {
        for operation in [Operation::Commit, Operation::Dispatch] {
            let required = self.check(gate, caller, record, operation)?;
            self.check_approval(gate, record, required)?;
        }
        Ok(())
    }

    /// Recheck after intent persistence, under the host's revocation/send lock.
    /// Successful validation itself is not a reusable dispatch token.
    pub fn validate_dispatch(
        &self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        expected: &Pin,
    ) -> Result<EffectRecord, Error> {
        let record = self.exact(expected)?;
        if record.action.state != ActionState::Dispatching {
            return Err(Error::Invalid);
        }
        self.dispatch_check(gate, caller, record)?;
        Ok(record.clone())
    }

    /// Cancellation releases only work that has never entered dispatch.
    pub fn cancel(
        &mut self,
        registry: &Registry,
        authority: &AuthoritySnapshot,
        now: &TimePoint,
        human: &AuthenticatedHuman,
        expected: &Pin,
    ) -> Result<EffectRecord, Error> {
        self.time(now)?;
        registry.time(now)?;
        let mut record = self.exact(expected)?.clone();
        if record.principal != human.principal
            || !authority.can_issue(&human.principal, &human.caller)
        {
            return Err(Error::Denied);
        }
        record.action.state = record.action.state.step(ActionEvent::Cancel)?;
        self.save(now, record)
    }

    /// Host-only receipt/reconciliation path. It deliberately works after
    /// revocation or expiry: reporting an earlier effect cannot create a new one.
    pub fn observe(
        &mut self,
        now: &TimePoint,
        expected: &Pin,
        observation: DeliveryObservation,
    ) -> Result<EffectRecord, Error> {
        self.time(now)?;
        let mut record = self.exact(expected)?.clone();
        if !matches!(
            record.action.state,
            ActionState::Dispatching | ActionState::UnknownDelivery
        ) || observation.connector != record.terms.connector
            || observation.dispatch_key != record.action.dispatch_key
        {
            return Err(Error::Denied);
        }
        match observation.outcome {
            DeliveryOutcome::Succeeded { receipt } => {
                record.action.state = record.action.state.step(ActionEvent::Success)?;
                record.action.provider_receipt = Some(receipt);
            }
            DeliveryOutcome::Failed { receipt } => {
                record.action.state = record.action.state.step(ActionEvent::Failure)?;
                record.action.provider_receipt = Some(receipt);
            }
            DeliveryOutcome::Unknown => {
                record.action.state = record.action.state.step(ActionEvent::Uncertain)?;
            }
        }
        self.save(now, record)
    }

    /// Trusted host access for reconciliation only, not a user projection.
    pub fn pending_delivery(&self, id: &ObjectId) -> Result<&EffectRecord, Error> {
        let record = self.entries.get(id).ok_or(Error::Denied)?;
        if !matches!(
            record.action.state,
            ActionState::Dispatching | ActionState::UnknownDelivery
        ) {
            return Err(Error::Invalid);
        }
        Ok(record)
    }

    /// Host persistence/adapter access only. UI/model callers use project.
    pub fn host_record(&self, id: &ObjectId) -> Result<&EffectRecord, Error> {
        self.entries.get(id).ok_or(Error::Denied)
    }

    pub fn project(
        &self,
        gate: &EffectGate<'_>,
        caller: &CallerId,
        id: &ObjectId,
    ) -> Result<EffectRecord, Error> {
        let record = self.entries.get(id).ok_or(Error::Denied)?;
        self.check(gate, caller, record, Operation::Commit)?;
        Ok(record.clone())
    }

    /// The principal can inspect execution status after its representative is
    /// revoked. This omits payload, approval text and source bodies.
    pub fn human_receipt(
        &self,
        authority: &AuthoritySnapshot,
        human: &AuthenticatedHuman,
        id: &ObjectId,
    ) -> Result<ActionRecord, Error> {
        let record = self.entries.get(id).ok_or(Error::Denied)?;
        if record.principal != human.principal
            || !authority.can_issue(&human.principal, &human.caller)
        {
            return Err(Error::Denied);
        }
        Ok(record.action.clone())
    }

    fn exact(&self, pin: &Pin) -> Result<&EffectRecord, Error> {
        let record = self.entries.get(&pin.id).ok_or(Error::Denied)?;
        if record.action.pin != *pin {
            return Err(Error::Stale);
        }
        Ok(record)
    }

    fn save(&mut self, now: &TimePoint, mut record: EffectRecord) -> Result<EffectRecord, Error> {
        record.action.pin.version = record.action.pin.version.next()?;
        self.entries
            .insert(record.action.pin.id.clone(), record.clone());
        self.clock = now.clone();
        Ok(record)
    }
}
