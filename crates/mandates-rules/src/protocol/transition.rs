use super::*;

impl ExchangeBook {
    pub(super) fn transition(
        limits: &ExchangeLimits,
        session: &mut Session,
        information: &mut InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        request: &ExchangeRequest,
    ) -> Result<ExchangeReceipt, Error> {
        let operation = request.command.operation();
        let next_cursor = session.record.cursor.checked_add(1).ok_or(Error::Limit)?;
        let mut object = None;
        let mut payload = None;
        let mut recipients: BTreeSet<_> = session
            .record
            .participants
            .iter()
            .filter(|r| *r != &request.representative)
            .cloned()
            .collect();
        let sender = gate
            .registry
            .representative(&request.representative)
            .ok_or(Error::Denied)?;
        match &request.command {
            ExchangeCommand::Join { expected } => {
                Self::expected(session, *expected)?;
                if !session.joined.insert(sender.id.clone()) {
                    return Err(Error::Invalid);
                }
                session.record.state = session.record.state.step(SessionEvent::Join)?;
            }
            ExchangeCommand::Propose {
                expected,
                counter,
                terms,
                expires_at,
                dependencies,
                disclosure,
            } => {
                Self::expected(session, *expected)?;
                if session.record.profile != ExchangeProfile::Bilateral
                    || session.record.state != SessionState::Active
                    || session.joined != session.record.participants
                    || *counter != session.record.active_proposal.is_some()
                    || expires_at.domain != gate.now.domain
                    || expires_at.value <= gate.now.value
                    || expires_at.value > session.record.expires_at.value
                {
                    return Err(Error::Invalid);
                }
                if dependencies.len() > limits.dependencies || terms.terms.len() > limits.objects {
                    return Err(Error::Limit);
                }
                for term in terms.terms.values() {
                    if let TermValue::Reference(pin) = term
                        && !dependencies.contains(pin)
                    {
                        return Err(Error::Invalid);
                    }
                    if let TermValue::Quantity(q) = term
                        && q.minimum > q.maximum
                    {
                        return Err(Error::Invalid);
                    }
                }
                if terms
                    .commitments
                    .keys()
                    .any(|p| !session.record.audience.principals.contains(p))
                {
                    return Err(Error::Denied);
                }
                Self::authorize_amounts(
                    gate,
                    caller,
                    &sender.id,
                    session,
                    Operation::Propose,
                    &terms.commitments,
                )?;
                if session.offers.len() >= limits.objects {
                    return Err(Error::Limit);
                }
                let context = information.prepare_context(
                    gate,
                    caller,
                    &sender.id,
                    &session.definition.purpose,
                    dependencies.clone(),
                )?;
                let pin = Pin {
                    id: Self::mint(&session.record.pin.id, "proposal", 0),
                    version: Version(
                        (session.offers.len() as u64)
                            .checked_add(1)
                            .ok_or(Error::Limit)?,
                    ),
                };
                session.record.active_proposal = Some(pin.clone());
                session.acceptances.clear();
                for pending in &mut session.authority {
                    if pending.state == AuthorityRequestState::Pending {
                        pending.state = AuthorityRequestState::Stale;
                    }
                }
                session.record.holds.remove(&Hold::Authority);
                session.record.holds.remove(&Hold::StaleInput);
                let proposal = Proposal {
                    pin: pin.clone(),
                    session: session.record.pin.id.clone(),
                    schema: terms.schema.clone(),
                    terms: terms.terms.clone(),
                    participants: session.record.participants.clone(),
                    audience: session.record.audience.clone(),
                    dependencies: dependencies.clone(),
                    expires_at: expires_at.clone(),
                    commitment_class: terms.commitment_class.clone(),
                    commitments: terms.commitments.clone(),
                };
                session.offers.push(StoredOffer {
                    proposal,
                    proposer: sender.id.clone(),
                    message: Self::mint(&session.record.pin.id, "message", next_cursor),
                    context,
                });
                object = Some(pin);
                payload = Some(disclosure.clone());
            }
            ExchangeCommand::Accept { expected, proposal } => {
                Self::expected(session, *expected)?;
                if session.record.profile != ExchangeProfile::Bilateral
                    || !session.record.holds.is_empty()
                {
                    return Err(Error::Denied);
                }
                let offer = Self::current_offer(session, proposal)?;
                Self::validate_offer(information, gate, session, offer)?;
                Self::authorize_amounts(
                    gate,
                    caller,
                    &sender.id,
                    session,
                    Operation::Accept,
                    &offer.proposal.commitments,
                )?;
                if session.acceptances.contains_key(&sender.id) {
                    return Err(Error::Conflict);
                }
                let authority =
                    Self::authorize(gate, caller, &sender.id, session, Operation::Accept)?;
                session.acceptances.insert(
                    sender.id.clone(),
                    Acceptance {
                        proposal: proposal.clone(),
                        representative: sender.id.clone(),
                        participants: session.record.participants.clone(),
                        authority,
                        at: gate.now.clone(),
                    },
                );
                if session.acceptances.len() == session.record.participants.len() {
                    Self::validate_acceptances(gate, session)?;
                    let agreement = Agreement {
                        pin: Pin {
                            id: Self::mint(
                                &session.record.pin.id,
                                "agreement",
                                session.agreements.len() as u64,
                            ),
                            version: Version(1),
                        },
                        proposal: proposal.clone(),
                        acceptances: session.acceptances.values().cloned().collect(),
                    };
                    session.agreements.push(agreement);
                    session.record.state = session.record.state.step(SessionEvent::Agree)?;
                }
                object = Some(proposal.clone());
            }
            ExchangeCommand::Reject { expected, proposal } => {
                Self::expected(session, *expected)?;
                Self::current_offer(session, proposal)?;
                if session.record.profile != ExchangeProfile::Bilateral {
                    return Err(Error::Denied);
                }
                session.record.active_proposal = None;
                session.acceptances.clear();
                session.record.holds.remove(&Hold::Authority);
                for pending in &mut session.authority {
                    if pending.state == AuthorityRequestState::Pending {
                        pending.state = AuthorityRequestState::Stale;
                    }
                }
                object = Some(proposal.clone());
            }
            ExchangeCommand::Withdraw { expected } => {
                Self::expected(session, *expected)?;
                if session.record.profile == ExchangeProfile::Bilateral {
                    session.record.state = session.record.state.step(SessionEvent::Close)?;
                } else {
                    session.record.participants.remove(&sender.id);
                    session.joined.remove(&sender.id);
                    session.roster = session.roster.next()?;
                    session.record.audience.principals =
                        Self::audience(gate, &session.record.participants)?;
                }
                session.acceptances.clear();
            }
            ExchangeCommand::Ask {
                disclosure,
                recipients: target,
            }
            | ExchangeCommand::Disclose {
                disclosure,
                recipients: target,
            } => {
                Self::target(session, target, &sender.id)?;
                recipients = target.clone();
                payload = Some(disclosure.clone());
                if matches!(request.command, ExchangeCommand::Ask { .. })
                    && !matches!(disclosure, OutboundContent::Question { .. })
                {
                    return Err(Error::Denied);
                }
                if matches!(request.command, ExchangeCommand::Ask { .. }) {
                    if session.queries >= session.record.limits.query_count {
                        return Err(Error::Limit);
                    }
                    session.queries = session.queries.checked_add(1).ok_or(Error::Limit)?;
                }
            }
            ExchangeCommand::RequestAuthority {
                expected,
                proposal,
                needed,
            } => {
                Self::expected(session, *expected)?;
                if proposal != &session.record.active_proposal {
                    return Err(Error::Stale);
                }
                if session.authority.len() >= limits.objects {
                    return Err(Error::Limit);
                }
                for old in &mut session.authority {
                    if old.representative == sender.id
                        && old.state == AuthorityRequestState::Pending
                    {
                        old.state = AuthorityRequestState::Stale;
                    }
                }
                let pin = Pin {
                    id: Self::mint(
                        &session.record.pin.id,
                        "authority",
                        session.authority.len() as u64,
                    ),
                    version: Version(1),
                };
                session.authority.push(PendingAuthority {
                    pin: pin.clone(),
                    representative: sender.id.clone(),
                    mandate: request.mandate.clone(),
                    proposal: proposal.clone(),
                    needed: needed.clone(),
                    state: AuthorityRequestState::Pending,
                });
                session.record.holds.insert(Hold::Authority);
                // The public notice says only that authority is pending. Details
                // and the missing operation stay in the principal's projection.
                object = Some(pin);
            }
            ExchangeCommand::Publish {
                roster,
                object: expected,
                operation,
                recipients: target,
                dependencies,
                disclosure,
            } => {
                if session.record.profile != ExchangeProfile::Deliberation
                    || *roster != session.roster
                {
                    return Err(Error::Stale);
                }
                if !matches!(
                    operation,
                    ExchangeOperation::Contribute
                        | ExchangeOperation::Interpret
                        | ExchangeOperation::Correct
                        | ExchangeOperation::Challenge
                        | ExchangeOperation::Assess
                        | ExchangeOperation::RequestInvestigation
                        | ExchangeOperation::Propose
                ) {
                    return Err(Error::Invalid);
                }
                Self::target(session, target, &sender.id)?;
                if dependencies.len() > limits.dependencies {
                    return Err(Error::Limit);
                }
                let context = information.prepare_context(
                    gate,
                    caller,
                    &sender.id,
                    &session.definition.purpose,
                    dependencies.clone(),
                )?;
                let pin = if let Some(expected) = expected {
                    let old = session
                        .objects
                        .get(&expected.id)
                        .and_then(|v| v.last())
                        .ok_or(Error::Denied)?;
                    if old.author != sender.id {
                        return Err(Error::Denied);
                    }
                    if old.pin != *expected {
                        return Err(Error::Stale);
                    }
                    if old.recipients != *target {
                        return Err(Error::Denied);
                    }
                    Pin {
                        id: expected.id.clone(),
                        version: expected.version.next()?,
                    }
                } else {
                    Pin {
                        id: Self::mint(
                            &session.record.pin.id,
                            "object",
                            session.objects.len() as u64,
                        ),
                        version: Version(1),
                    }
                };
                if checked_count(session.objects.values().map(Vec::len))? >= limits.objects {
                    return Err(Error::Limit);
                }
                session
                    .objects
                    .entry(pin.id.clone())
                    .or_default()
                    .push(SharedObject {
                        pin: pin.clone(),
                        author: sender.id.clone(),
                        operation: operation.clone(),
                        recipients: target.clone(),
                        context,
                        message: Self::mint(&session.record.pin.id, "message", next_cursor),
                        roster: session.roster,
                    });
                object = Some(pin);
                recipients = target.clone();
                payload = Some(disclosure.clone());
            }
        }
        session.record.cursor = next_cursor;
        session.record.pin.version = session.record.pin.version.next()?;
        let mut envelope = Self::envelope(
            session,
            &sender.id,
            operation,
            object.clone(),
            payload,
            recipients,
        );
        if matches!(request.command, ExchangeCommand::Ask { .. }) {
            envelope.route = MessageRoute::TargetedInquiry;
        }
        Self::check_queue(information, session, &envelope.recipients)?;
        information.send_notice(gate, caller, &envelope.id.0.clone(), envelope.clone())?;
        let text = information.sent_content(gate, &sender.id, &envelope.id)?;
        if text.len() > session.record.limits.context_bytes {
            return Err(Error::Limit);
        }
        if let ExchangeCommand::Propose { terms, .. } = &request.command {
            let permitted: OfferTerms =
                decode(text.as_bytes(), session.record.limits.context_bytes)?;
            if &permitted != terms {
                return Err(Error::Denied);
            }
        }
        Ok(ExchangeReceipt {
            session: session.record.pin.clone(),
            object,
            agreement: session.agreements.last().map(|a| a.pin.clone()),
        })
    }
}
