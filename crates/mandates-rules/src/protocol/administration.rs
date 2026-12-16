use super::*;

impl ExchangeBook {
    pub fn administer(
        &mut self,
        information: &mut InformationSpace,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        session_id: &ObjectId,
        command: HostExchangeCommand,
    ) -> Result<ExchangeReceipt, Error> {
        self.time(gate)?;
        let session = self.sessions.get(session_id).ok_or(Error::Denied)?;
        let controlling_principal = match &command {
            HostExchangeCommand::ResolveAuthority { request, .. } => {
                let pending = session
                    .authority
                    .iter()
                    .find(|p| &p.pin == request)
                    .ok_or(Error::Denied)?;
                &gate
                    .registry
                    .representative(&pending.representative)
                    .ok_or(Error::Denied)?
                    .principal
            }
            _ => &session.definition.owner,
        };
        if !gate.authority.can_issue(controlling_principal, caller) {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(caller, "administer", key, &(session_id, &command))?;
        if let Some(old) = old {
            return Ok(old);
        }
        let mut next = self.clone();
        let mut next_information = information.clone();
        let s = next.sessions.get_mut(session_id).ok_or(Error::Denied)?;
        let mut object = None;
        match command {
            HostExchangeCommand::Membership {
                expected_roster,
                participants,
            } => {
                if s.record.profile != ExchangeProfile::Deliberation || expected_roster != s.roster
                {
                    return Err(Error::Stale);
                }
                if matches!(s.record.state, SessionState::Closed | SessionState::Expired)
                    || gate.now.value >= s.record.expires_at.value
                {
                    return Err(Error::Denied);
                }
                if participants.len() < 2
                    || participants.len() > self.limits.participants
                    || !participants.contains(&s.definition.creator)
                {
                    return Err(Error::Invalid);
                }
                let principals = Self::audience(gate, &participants)?;
                s.joined.retain(|id| participants.contains(id));
                s.record.participants = participants;
                s.record.audience.principals = principals;
                s.roster = s.roster.next()?;
                s.record.cursor = s.record.cursor.checked_add(1).ok_or(Error::Limit)?;
                if s.record.cursor > s.record.limits.messages {
                    return Err(Error::Limit);
                }
                let creator = gate
                    .registry
                    .representative(&s.definition.creator)
                    .ok_or(Error::Denied)?;
                Self::authorize(gate, &creator.actor, &creator.id, s, Operation::Invite)?;
                let recipients = s
                    .record
                    .participants
                    .iter()
                    .filter(|id| **id != creator.id)
                    .cloned()
                    .collect();
                let envelope = Self::envelope(
                    s,
                    &creator.id,
                    ExchangeOperation::Invite,
                    None,
                    None,
                    recipients,
                );
                Self::check_queue(&next_information, s, &envelope.recipients)?;
                next_information.send_notice(
                    gate,
                    &creator.actor,
                    &envelope.id.0.clone(),
                    envelope.clone(),
                )?;
                if next_information
                    .sent_content(gate, &creator.id, &envelope.id)?
                    .len()
                    > s.record.limits.context_bytes
                {
                    return Err(Error::Limit);
                }
            }
            HostExchangeCommand::Hold {
                expected,
                hold,
                enabled,
            } => {
                Self::expected(s, expected)?;
                if hold == Hold::Authority {
                    return Err(Error::Invalid);
                }
                if enabled {
                    s.record.holds.insert(hold);
                } else {
                    s.record.holds.remove(&hold);
                }
            }
            HostExchangeCommand::Expire { expected } => {
                Self::expected(s, expected)?;
                if gate.now.value < s.record.expires_at.value
                    || matches!(
                        s.record.state,
                        SessionState::Agreed | SessionState::Closed | SessionState::Expired
                    )
                {
                    return Err(Error::Invalid);
                }
                s.record.state = s.record.state.step(SessionEvent::Expire)?;
                s.acceptances.clear();
                for request in &mut s.authority {
                    if request.state == AuthorityRequestState::Pending {
                        request.state = AuthorityRequestState::Stale;
                    }
                }
            }
            HostExchangeCommand::ResolveAuthority {
                request,
                mandate,
                resume,
            } => {
                let index = s
                    .authority
                    .iter()
                    .position(|p| p.pin == request)
                    .ok_or(Error::Denied)?;
                let pending = &s.authority[index];
                if pending.state != AuthorityRequestState::Pending
                    || pending.proposal != s.record.active_proposal
                    || pending.mandate != mandate
                {
                    return Err(Error::Stale);
                }
                if gate.now.value >= s.record.expires_at.value
                    || matches!(
                        s.record.state,
                        SessionState::Agreed | SessionState::Closed | SessionState::Expired
                    )
                {
                    return Err(Error::Denied);
                }
                let r = gate
                    .registry
                    .representative(&pending.representative)
                    .ok_or(Error::Denied)?;
                if mandate.id != r.mandate.id || mandate.version != r.mandate.version {
                    return Err(Error::Stale);
                }
                if let Some(pin) = &pending.proposal {
                    Self::validate_offer(&next_information, gate, s, Self::current_offer(s, pin)?)?;
                }
                if resume {
                    Self::authorize(gate, &r.actor, &r.id, s, pending.needed.clone())?;
                }
                s.authority[index].state = if resume {
                    AuthorityRequestState::Resumed
                } else {
                    AuthorityRequestState::Declined
                };
                if !resume {
                    s.record.active_proposal = None;
                    s.acceptances.clear();
                    for other in &mut s.authority {
                        if other.state == AuthorityRequestState::Pending {
                            other.state = AuthorityRequestState::Stale;
                        }
                    }
                }
                if !s
                    .authority
                    .iter()
                    .any(|p| p.state == AuthorityRequestState::Pending)
                {
                    s.record.holds.remove(&Hold::Authority);
                }
                object = Some(request);
            }
        }
        s.record.pin.version = s.record.pin.version.next()?;
        let receipt = ExchangeReceipt {
            session: s.record.pin.clone(),
            object,
            agreement: s.agreements.last().map(|a| a.pin.clone()),
        };
        next.record(caller, "administer", key, digest, receipt.clone(), gate.now);
        *self = next;
        *information = next_information;
        Ok(receipt)
    }
}
