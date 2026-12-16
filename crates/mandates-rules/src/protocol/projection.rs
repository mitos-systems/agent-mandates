use super::*;

pub(crate) struct CasePublication {
    pub case: Pin,
    pub policy: Pin,
    pub purpose: Purpose,
    pub owner: PrincipalRef,
    pub resource: ResourceRef,
    pub audience: BTreeSet<RepresentativeId>,
    pub participants: BTreeSet<RepresentativeId>,
    pub object: PublicExchangeObject,
    pub credit: PublicationCredit,
}

impl ExchangeBook {
    pub(crate) fn case_publication(
        &self,
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        reader: &RepresentativeId,
        session_id: &ObjectId,
        pin: &Pin,
    ) -> Result<CasePublication, Error> {
        self.time(gate)?;
        let session = self.sessions.get(session_id).ok_or(Error::Denied)?;
        Self::authorize(gate, caller, reader, session, Operation::Read)?;
        if session.record.profile != ExchangeProfile::Deliberation {
            return Err(Error::Invalid);
        }
        let stored = session
            .objects
            .get(&pin.id)
            .and_then(|v| v.last())
            .filter(|object| &object.pin == pin)
            .ok_or(Error::Denied)?;
        // A case dependency requests one exact publication. Projecting the whole
        // exchange here repeatedly authorized every unrelated object in the
        // session for every dependency. Share the same per-object checks without
        // retaining authorization results across reads or source changes.
        let object = Self::project_object(information, gate, reader, session, stored)
            .ok_or(Error::Denied)?;
        let mut audience = stored.recipients.clone();
        audience.insert(stored.author.clone());
        Ok(CasePublication {
            case: session.definition.case.clone(),
            policy: session.definition.policy.clone(),
            purpose: session.definition.purpose.clone(),
            owner: session.definition.owner.clone(),
            resource: session.definition.resource.clone(),
            audience,
            participants: session.record.participants.clone(),
            object,
            credit: information.sent_credit(gate, &stored.author, &stored.message)?,
        })
    }

    /// The caller must first authorize a session read. Both full exchange views
    /// and exact case lookups use this audience/context/egress boundary.
    fn project_object(
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        reader: &RepresentativeId,
        session: &Session,
        object: &SharedObject,
    ) -> Option<PublicExchangeObject> {
        if &object.author != reader && !object.recipients.contains(reader) {
            return None;
        }
        let author = gate.registry.representative(&object.author)?;
        information
            .serve_context(gate, &author.actor, &object.context)
            .ok()?;
        let text = information
            .sent_content(gate, &object.author, &object.message)
            .ok()?;
        Some(PublicExchangeObject {
            pin: object.pin.clone(),
            author: object.author.clone(),
            operation: object.operation.clone(),
            text,
            roster: object.roster,
            stale_roster: object.roster != session.roster,
        })
    }

    pub fn project(
        &self,
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        session_id: &ObjectId,
        representative: &RepresentativeId,
    ) -> Result<ExchangeProjection, Error> {
        self.time(gate)?;
        let session = self.sessions.get(session_id).ok_or(Error::Denied)?;
        Self::authorize(gate, caller, representative, session, Operation::Read)?;
        let mut holds = session.record.holds.clone();
        let state = if gate.now.value >= session.record.expires_at.value
            && !matches!(
                session.record.state,
                SessionState::Agreed | SessionState::Closed
            ) {
            SessionState::Expired
        } else {
            session.record.state.clone()
        };
        let offer = session
            .record
            .active_proposal
            .as_ref()
            .and_then(|pin| Self::current_offer(session, pin).ok())
            .and_then(|offer| {
                if Self::validate_offer(information, gate, session, offer).is_err()
                    || Self::validate_acceptances(gate, session).is_err()
                {
                    holds.insert(Hold::StaleInput);
                    return None;
                }
                Some(PublicOffer {
                    pin: offer.proposal.pin.clone(),
                    terms: OfferTerms {
                        schema: offer.proposal.schema.clone(),
                        terms: offer.proposal.terms.clone(),
                        commitment_class: offer.proposal.commitment_class.clone(),
                        commitments: offer.proposal.commitments.clone(),
                    },
                    participants: offer.proposal.participants.clone(),
                    expires_at: offer.proposal.expires_at.clone(),
                })
            });
        let objects = session
            .objects
            .values()
            .filter_map(|v| v.last())
            .filter_map(|object| {
                Self::project_object(information, gate, representative, session, object)
            })
            .collect();
        Ok(ExchangeProjection {
            session: session.record.pin.clone(),
            roster: session.roster,
            profile: session.record.profile.clone(),
            state,
            holds,
            participants: session.record.participants.clone(),
            joined: session.joined.clone(),
            offer,
            agreement: session.agreements.last().map(|a| a.pin.clone()),
            objects,
            pending_authority: session
                .authority
                .iter()
                .filter(|p| {
                    &p.representative == representative && p.state == AuthorityRequestState::Pending
                })
                .cloned()
                .collect(),
        })
    }

    pub fn strategy_input(
        &self,
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        session_id: &ObjectId,
        context: &ContextTicket,
    ) -> Result<ExchangeStrategyInput, Error> {
        let projection = information.serve_context(gate, caller, context)?;
        let view = self.project(
            information,
            gate,
            caller,
            session_id,
            &projection.representative,
        )?;
        let s = self.sessions.get(session_id).ok_or(Error::Denied)?;
        let mut candidates = if !view.joined.contains(&projection.representative) {
            vec![ExchangeOperation::Join]
        } else if view.profile == ExchangeProfile::Bilateral {
            let mut ops = vec![
                ExchangeOperation::Ask,
                ExchangeOperation::Disclose,
                ExchangeOperation::Withdraw,
                ExchangeOperation::RequestAuthority,
            ];
            if view.state == SessionState::Active {
                ops.push(if s.record.active_proposal.is_some() {
                    ExchangeOperation::Counterpropose
                } else {
                    ExchangeOperation::Propose
                });
                if view.offer.is_some() {
                    ops.extend([ExchangeOperation::Accept, ExchangeOperation::Reject]);
                }
            }
            ops
        } else {
            vec![
                ExchangeOperation::Contribute,
                ExchangeOperation::Interpret,
                ExchangeOperation::Correct,
                ExchangeOperation::Challenge,
                ExchangeOperation::Assess,
                ExchangeOperation::RequestInvestigation,
                ExchangeOperation::Propose,
                ExchangeOperation::Ask,
                ExchangeOperation::Disclose,
                ExchangeOperation::Withdraw,
                ExchangeOperation::RequestAuthority,
            ]
        };
        if matches!(
            view.state,
            SessionState::Agreed | SessionState::Closed | SessionState::Expired
        ) {
            candidates.clear();
        }
        if view.holds.contains(&Hold::Policy) || view.holds.contains(&Hold::Reconciliation) {
            candidates.retain(|op| {
                matches!(
                    op,
                    ExchangeOperation::Withdraw | ExchangeOperation::RequestAuthority
                )
            });
        }
        if !view.holds.is_empty() {
            candidates.retain(|op| *op != ExchangeOperation::Accept);
        }
        if s.record.cursor >= s.record.limits.messages {
            candidates.clear();
        }
        if s.queries >= s.record.limits.query_count {
            candidates.retain(|op| *op != ExchangeOperation::Ask);
        }
        candidates.retain(|op| {
            *op != ExchangeOperation::Accept
                || (!s.acceptances.contains_key(&projection.representative)
                    && s.offers.last().is_some_and(|offer| {
                        Self::authorize_amounts(
                            gate,
                            caller,
                            &projection.representative,
                            s,
                            Operation::Accept,
                            &offer.proposal.commitments,
                        )
                        .is_ok()
                    }))
        });
        candidates.retain(|operation| {
            if matches!(
                operation,
                ExchangeOperation::Ask
                    | ExchangeOperation::Disclose
                    | ExchangeOperation::Contribute
                    | ExchangeOperation::Interpret
                    | ExchangeOperation::Correct
                    | ExchangeOperation::Challenge
                    | ExchangeOperation::Assess
                    | ExchangeOperation::RequestInvestigation
            ) || (*operation == ExchangeOperation::Propose
                && view.profile == ExchangeProfile::Deliberation)
            {
                s.joined
                    .iter()
                    .filter(|id| **id != projection.representative)
                    .any(|id| {
                        Self::authorize_to(
                            gate,
                            caller,
                            &projection.representative,
                            s,
                            exchange_capability(operation),
                            Some(&BTreeSet::from([id.clone()])),
                        )
                        .is_ok()
                    })
            } else {
                Self::authorize(
                    gate,
                    caller,
                    &projection.representative,
                    s,
                    exchange_capability(operation),
                )
                .is_ok()
            }
        });
        let input = ExchangeStrategyInput {
            exchange: view,
            context: projection,
            legal_operations: candidates,
        };
        // Budget the entire model-facing value, including escaped text, offer
        // terms, metadata and operation names. Never truncate an exact offer.
        if serde_json::to_vec(&input)
            .map_err(|_| Error::Invalid)?
            .len()
            > s.record.limits.context_bytes
        {
            return Err(Error::Limit);
        }
        Ok(input)
    }

    /// Rechecks historical agreement before the host may consider a commitment.
    /// Returning a record neither authorizes Commit nor reserves/delivers anything.
    pub fn current_agreement(
        &self,
        information: &InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        session_id: &ObjectId,
        representative: &RepresentativeId,
    ) -> Result<AgreementEvidence, Error> {
        self.project(information, gate, caller, session_id, representative)?;
        let s = self.sessions.get(session_id).ok_or(Error::Denied)?;
        if s.record.state != SessionState::Agreed
            || !s.record.holds.is_empty()
            || gate.now.value >= s.record.expires_at.value
        {
            return Err(Error::Denied);
        }
        let proposal = s.record.active_proposal.as_ref().ok_or(Error::Stale)?;
        Self::validate_offer(information, gate, s, Self::current_offer(s, proposal)?)?;
        Self::validate_acceptances(gate, s)?;
        let agreement = s.agreements.last().ok_or(Error::Denied)?;
        Ok(AgreementEvidence {
            agreement: agreement.pin.clone(),
            proposal: agreement.proposal.clone(),
            participants: s.record.participants.clone(),
        })
    }
}
