//! Checked exchange profiles. Protocol agreement is historical/advisory state,
//! never a resource reservation, human decision, or external delivery claim.

use crate::*;

mod administration;
mod projection;
pub(crate) use projection::CasePublication;
mod transition;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredOffer {
    proposal: Proposal,
    proposer: RepresentativeId,
    message: ObjectId,
    context: ContextTicket,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SharedObject {
    pin: Pin,
    author: RepresentativeId,
    operation: ExchangeOperation,
    recipients: BTreeSet<RepresentativeId>,
    context: ContextTicket,
    message: ObjectId,
    roster: Version,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Session {
    definition: OpenExchange,
    record: ExchangeSession,
    roster: Version,
    joined: BTreeSet<RepresentativeId>,
    offers: Vec<StoredOffer>,
    acceptances: BTreeMap<RepresentativeId, Acceptance>,
    agreements: Vec<Agreement>,
    objects: BTreeMap<ObjectId, Vec<SharedObject>>,
    authority: Vec<PendingAuthority>,
    queries: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Retry {
    caller: CallerId,
    operation: String,
    key: String,
    digest: [u8; 32],
    receipt: ExchangeReceipt,
}

/// Session and retry history. Use [Self::project] for a participant view.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeBook {
    #[serde(deserialize_with = "crate::lifecycle::contract_version")]
    contract_version: u32,
    clock: TimePoint,
    limits: ExchangeLimits,
    sessions: BTreeMap<ObjectId, Session>,
    retries: Vec<Retry>,
}

impl std::fmt::Debug for ExchangeBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeBook")
            .field("governed_contents", &"[redacted]")
            .finish()
    }
}

/// Host strategy that proposes a next step from a checked participant view.
pub trait ExchangeStrategy {
    fn propose(&mut self, input: &ExchangeStrategyInput) -> Result<Option<ExchangeCommand>, Error>;
}

impl ExchangeBook {
    pub fn new(clock: TimePoint, limits: ExchangeLimits) -> Self {
        Self {
            contract_version: CONTRACT_VERSION,
            clock,
            limits,
            sessions: BTreeMap::new(),
            retries: Vec::new(),
        }
    }

    fn time(&self, gate: &InformationGate<'_>) -> Result<(), Error> {
        if self.contract_version != CONTRACT_VERSION {
            return Err(Error::Invalid);
        }
        gate.registry.time(gate.now)?;
        if gate.now.domain != self.clock.domain || gate.now.value < self.clock.value {
            return Err(Error::Clock);
        }
        if !gate.authority.fresh {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn retry<T: Serialize>(
        &self,
        caller: &CallerId,
        operation: &str,
        key: &str,
        command: &T,
    ) -> Result<([u8; 32], Option<ExchangeReceipt>), Error> {
        if key.is_empty() || key.len() > self.limits.text_bytes {
            return Err(Error::Limit);
        }
        let bytes = serde_json::to_vec(command).map_err(|_| Error::Invalid)?;
        let digest = Sha256::digest(bytes).into();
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
        Ok((digest, None))
    }

    fn record(
        &mut self,
        caller: &CallerId,
        operation: &str,
        key: &str,
        digest: [u8; 32],
        receipt: ExchangeReceipt,
        now: &TimePoint,
    ) -> ExchangeReceipt {
        self.clock = now.clone();
        self.retries.push(Retry {
            caller: caller.clone(),
            operation: operation.into(),
            key: key.into(),
            digest,
            receipt: receipt.clone(),
        });
        receipt
    }

    fn audience(
        gate: &InformationGate<'_>,
        members: &BTreeSet<RepresentativeId>,
    ) -> Result<BTreeSet<PrincipalRef>, Error> {
        members
            .iter()
            .map(|id| {
                gate.registry
                    .representative(id)
                    .map(|r| r.principal.clone())
                    .ok_or(Error::Denied)
            })
            .collect()
    }

    fn authorize(
        gate: &InformationGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        session: &Session,
        operation: Operation,
    ) -> Result<Vec<MandateBinding>, Error> {
        Self::authorize_to(gate, caller, representative, session, operation, None)
    }

    fn authorize_to(
        gate: &InformationGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        session: &Session,
        operation: Operation,
        targets: Option<&BTreeSet<RepresentativeId>>,
    ) -> Result<Vec<MandateBinding>, Error> {
        if !session.record.participants.contains(representative) {
            return Err(Error::Denied);
        }
        let recipients = if operation == Operation::Read {
            BTreeSet::new()
        } else if let Some(targets) = targets {
            Self::audience(gate, targets)?
        } else {
            Self::audience(
                gate,
                &session
                    .record
                    .participants
                    .iter()
                    .filter(|r| *r != representative)
                    .cloned()
                    .collect(),
            )?
        };
        gate.registry.authorize(
            caller,
            gate.authority,
            gate.now,
            representative,
            &AccessRequest {
                operation,
                resources: BTreeSet::from([session.definition.resource.clone()]),
                recipients,
                purpose: session.definition.purpose.clone(),
                amounts: BTreeMap::new(),
            },
        )
    }

    fn mint(session: &ObjectId, kind: &str, number: u64) -> ObjectId {
        let bytes = serde_json::to_vec(&(session, kind, number)).expect("string/u64 serialization");
        ObjectId(format!("exchange.{:x}", Sha256::digest(bytes)))
    }

    fn envelope(
        session: &Session,
        sender: &RepresentativeId,
        operation: ExchangeOperation,
        object: Option<Pin>,
        payload: Option<OutboundContent>,
        recipients: BTreeSet<RepresentativeId>,
    ) -> SendMessage {
        SendMessage {
            id: Self::mint(&session.record.pin.id, "message", session.record.cursor),
            sender: sender.clone(),
            recipients,
            resource: session.definition.resource.clone(),
            purpose: session.definition.purpose.clone(),
            route: MessageRoute::SharedContribution,
            content: OutboundContent::Protocol(ProtocolNotice {
                session: session.record.pin.id.clone(),
                operation,
                object,
                payload: payload.map(Box::new),
            }),
        }
    }

    pub fn open(
        &mut self,
        information: &mut InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        definition: OpenExchange,
    ) -> Result<ExchangeReceipt, Error> {
        self.time(gate)?;
        if !gate.authority.can_issue(&definition.owner, caller) {
            return Err(Error::Denied);
        }
        if self
            .sessions
            .get(&definition.id)
            .is_some_and(|s| s.definition.owner != definition.owner)
        {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(caller, "open", key, &definition)?;
        if let Some(old) = old {
            return Ok(old);
        }
        if self.sessions.contains_key(&definition.id) {
            return Err(Error::Conflict);
        }
        if self.sessions.len() >= self.limits.sessions
            || definition.participants.len() > self.limits.participants
        {
            return Err(Error::Limit);
        }
        if definition.id.0.is_empty()
            || definition.id.0.len() > self.limits.text_bytes
            || definition.participants.len() < 2
            || !definition.participants.contains(&definition.creator)
            || definition.expires_at.domain != gate.now.domain
            || definition.expires_at.value <= gate.now.value
            || definition.limits.messages == 0
        {
            return Err(Error::Invalid);
        }
        let principals = Self::audience(gate, &definition.participants)?;
        if definition.profile == ExchangeProfile::Bilateral
            && (definition.participants.len() != 2 || principals.len() != 2)
        {
            return Err(Error::Invalid);
        }
        let session = Session {
            record: ExchangeSession {
                pin: Pin {
                    id: definition.id.clone(),
                    version: Version(1),
                },
                case: definition.case.clone(),
                profile: definition.profile.clone(),
                state: SessionState::Invited,
                holds: BTreeSet::new(),
                participants: definition.participants.clone(),
                audience: Audience {
                    principals,
                    purpose: definition.purpose.clone(),
                    policy: definition.policy.clone(),
                },
                expires_at: definition.expires_at.clone(),
                limits: definition.limits.clone(),
                cursor: 1,
                active_proposal: None,
                alternatives: Vec::new(),
                recommendations: BTreeMap::new(),
            },
            roster: Version(1),
            joined: BTreeSet::from([definition.creator.clone()]),
            offers: Vec::new(),
            acceptances: BTreeMap::new(),
            agreements: Vec::new(),
            objects: BTreeMap::new(),
            authority: Vec::new(),
            queries: 0,
            definition,
        };
        let creator = gate
            .registry
            .representative(&session.definition.creator)
            .ok_or(Error::Denied)?;
        if creator.principal != session.definition.owner {
            return Err(Error::Denied);
        }
        Self::authorize(
            gate,
            &creator.actor,
            &creator.id,
            &session,
            Operation::Invite,
        )?;
        let recipients = session
            .record
            .participants
            .iter()
            .filter(|id| **id != creator.id)
            .cloned()
            .collect();
        let envelope = Self::envelope(
            &session,
            &creator.id,
            ExchangeOperation::Invite,
            None,
            None,
            recipients,
        );
        let mut next_information = information.clone();
        Self::check_queue(&next_information, &session, &envelope.recipients)?;
        next_information.send_notice(
            gate,
            &creator.actor,
            &envelope.id.0.clone(),
            envelope.clone(),
        )?;
        if next_information
            .sent_content(gate, &creator.id, &envelope.id)?
            .len()
            > session.record.limits.context_bytes
        {
            return Err(Error::Limit);
        }
        let receipt = ExchangeReceipt {
            session: session.record.pin.clone(),
            object: None,
            agreement: None,
        };
        self.sessions.insert(session.record.pin.id.clone(), session);
        *information = next_information;
        Ok(self.record(caller, "open", key, digest, receipt, gate.now))
    }

    fn expected(session: &Session, expected: Version) -> Result<(), Error> {
        if session.record.pin.version != expected {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn current_offer<'a>(session: &'a Session, proposal: &Pin) -> Result<&'a StoredOffer, Error> {
        if session.record.active_proposal.as_ref() != Some(proposal) {
            return Err(Error::Stale);
        }
        session
            .offers
            .last()
            .filter(|o| &o.proposal.pin == proposal)
            .ok_or(Error::Stale)
    }

    fn validate_offer(
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        session: &Session,
        offer: &StoredOffer,
    ) -> Result<(), Error> {
        if gate.now.value >= offer.proposal.expires_at.value
            || offer.proposal.expires_at.domain != gate.now.domain
        {
            return Err(Error::Stale);
        }
        let proposer = gate
            .registry
            .representative(&offer.proposer)
            .ok_or(Error::Denied)?;
        Self::authorize(
            gate,
            &proposer.actor,
            &proposer.id,
            session,
            Operation::Propose,
        )?;
        information.serve_context(gate, &proposer.actor, &offer.context)?;
        information.sent_content(gate, &offer.proposer, &offer.message)?;
        Ok(())
    }

    fn authorize_amounts(
        gate: &InformationGate<'_>,
        caller: &CallerId,
        representative: &RepresentativeId,
        session: &Session,
        operation: Operation,
        commitments: &BTreeMap<PrincipalRef, BTreeMap<ResourceRef, u64>>,
    ) -> Result<(), Error> {
        let principal = &gate
            .registry
            .representative(representative)
            .ok_or(Error::Denied)?
            .principal;
        let amounts = commitments.get(principal).cloned().unwrap_or_default();
        let mut resources: BTreeSet<_> = amounts.keys().cloned().collect();
        resources.insert(session.definition.resource.clone());
        gate.registry.authorize(
            caller,
            gate.authority,
            gate.now,
            representative,
            &AccessRequest {
                operation,
                resources,
                recipients: BTreeSet::new(),
                purpose: session.definition.purpose.clone(),
                amounts,
            },
        )?;
        Ok(())
    }

    /// In-memory atomicity spans protocol state and mailbox/query effects. The
    /// owning host must persist both in one authoritative transaction.
    pub fn apply(
        &mut self,
        information: &mut InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        request: ExchangeRequest,
    ) -> Result<ExchangeReceipt, Error> {
        self.time(gate)?;
        let session = self.sessions.get(&request.session).ok_or(Error::Denied)?;
        let representative = gate
            .registry
            .representative(&request.representative)
            .ok_or(Error::Denied)?;
        if &representative.actor != caller {
            return Err(Error::Denied);
        }
        let operation = request.command.operation();
        let operation_key = format!("{operation:?}");
        let (digest, old) = self.retry(caller, &operation_key, key, &request)?;
        if let Some(old) = old {
            return Ok(old);
        }
        // A successful deliberation withdrawal removes its own membership.
        // Require membership only for a new transition.
        if !session
            .record
            .participants
            .contains(&request.representative)
        {
            return Err(Error::Denied);
        }
        if representative.mandate.id != request.mandate.id
            || representative.mandate.version != request.mandate.version
        {
            return Err(Error::Stale);
        }
        let targets = match &request.command {
            ExchangeCommand::Publish { recipients, .. }
            | ExchangeCommand::Ask { recipients, .. }
            | ExchangeCommand::Disclose { recipients, .. } => Some(recipients),
            _ => None,
        };
        Self::authorize_to(
            gate,
            caller,
            &request.representative,
            session,
            exchange_capability(&operation),
            targets,
        )?;
        if gate.now.value >= session.record.expires_at.value
            || matches!(
                session.record.state,
                SessionState::Closed | SessionState::Expired | SessionState::Agreed
            )
        {
            return Err(Error::Denied);
        }
        if session.record.cursor >= session.record.limits.messages {
            return Err(Error::Limit);
        }
        if (session.record.holds.contains(&Hold::Policy)
            || session.record.holds.contains(&Hold::Reconciliation))
            && !matches!(
                request.command,
                ExchangeCommand::Withdraw { .. } | ExchangeCommand::RequestAuthority { .. }
            )
        {
            return Err(Error::Denied);
        }
        if !matches!(request.command, ExchangeCommand::Join { .. })
            && !session.joined.contains(&request.representative)
        {
            return Err(Error::Denied);
        }
        let mut next = self.clone();
        let mut next_information = information.clone();
        let s = next
            .sessions
            .get_mut(&request.session)
            .ok_or(Error::Denied)?;
        let receipt = Self::transition(
            &self.limits,
            s,
            &mut next_information,
            gate,
            caller,
            &request,
        )?;
        next.record(
            caller,
            &operation_key,
            key,
            digest,
            receipt.clone(),
            gate.now,
        );
        *self = next;
        *information = next_information;
        Ok(receipt)
    }

    fn target(
        session: &Session,
        target: &BTreeSet<RepresentativeId>,
        sender: &RepresentativeId,
    ) -> Result<(), Error> {
        if target.is_empty() || target.contains(sender) || !target.is_subset(&session.joined) {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn validate_acceptances(gate: &InformationGate<'_>, session: &Session) -> Result<(), Error> {
        for acceptance in session.acceptances.values() {
            let r = gate
                .registry
                .representative(&acceptance.representative)
                .ok_or(Error::Denied)?;
            let current = Self::authorize(gate, &r.actor, &r.id, session, Operation::Accept)?;
            let offer = Self::current_offer(session, &acceptance.proposal)?;
            Self::authorize_amounts(
                gate,
                &r.actor,
                &r.id,
                session,
                Operation::Accept,
                &offer.proposal.commitments,
            )?;
            if current != acceptance.authority
                || session.record.active_proposal.as_ref() != Some(&acceptance.proposal)
                || acceptance.participants != session.record.participants
            {
                return Err(Error::Stale);
            }
        }
        Ok(())
    }

    fn check_queue(
        information: &InformationSpace,
        session: &Session,
        recipients: &BTreeSet<RepresentativeId>,
    ) -> Result<(), Error> {
        if recipients.iter().any(|r| {
            information.pending_protocol(&session.record.pin.id, r) >= session.record.limits.queued
        }) {
            return Err(Error::Limit);
        }
        Ok(())
    }
}
