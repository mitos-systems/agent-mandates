use super::*;

pub(crate) struct PublicationCredit {
    pub attribution: Attribution,
    pub reviewed: bool,
    pub human_origins: Vec<(CallerId, HumanInteractionKind)>,
}

type GovernedOutbound = (
    String,
    Attribution,
    Vec<MandateBinding>,
    BTreeMap<ObjectId, Version>,
);

pub(crate) fn exchange_capability(operation: &ExchangeOperation) -> Operation {
    match operation {
        ExchangeOperation::Invite => Operation::Invite,
        ExchangeOperation::Join => Operation::Join,
        ExchangeOperation::Ask => Operation::Inquire,
        ExchangeOperation::Disclose => Operation::Disclose,
        ExchangeOperation::Propose | ExchangeOperation::Counterpropose => Operation::Propose,
        ExchangeOperation::Accept => Operation::Accept,
        ExchangeOperation::Reject => Operation::Reject,
        ExchangeOperation::Withdraw => Operation::Withdraw,
        ExchangeOperation::RequestAuthority => Operation::RequestAuthority,
        ExchangeOperation::Contribute => Operation::Contribute,
        ExchangeOperation::Interpret => Operation::Interpret,
        ExchangeOperation::Correct => Operation::Correct,
        ExchangeOperation::Challenge => Operation::Challenge,
        ExchangeOperation::Assess => Operation::Assess,
        ExchangeOperation::RequestInvestigation => Operation::Investigate,
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TextReview {
    draft: ReviewDraft,
    human: CallerId,
    context: ContextTicket,
    revoked: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct QueryUse {
    principal: PrincipalRef,
    session: ObjectId,
    family: String,
    count: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Message {
    command: SendMessage,
    principal: PrincipalRef,
    authority: Vec<MandateBinding>,
    policies: BTreeMap<ObjectId, Version>,
    at: TimePoint,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mailbox {
    // One authoritative consumption cursor per stream. No duplicate registry
    // cursor is maintained; the host joins this with its representative view.
    consumed: u64,
    messages: Vec<ObjectId>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Messaging {
    reviews: BTreeMap<ObjectId, TextReview>,
    catalogs: BTreeMap<ObjectId, QuestionCatalog>,
    messages: BTreeMap<ObjectId, Message>,
    mailboxes: BTreeMap<RepresentativeId, Mailbox>,
    queries: Vec<QueryUse>,
}

impl Messaging {
    pub(super) fn review_count(&self) -> usize {
        self.reviews.len()
    }
    pub(super) fn active_reviews(&self) -> usize {
        self.reviews.values().filter(|r| !r.revoked).count()
    }
}

impl InformationSpace {
    fn recipients(
        &self,
        gate: &InformationGate<'_>,
        recipients: &BTreeSet<RepresentativeId>,
    ) -> Result<BTreeSet<PrincipalRef>, Error> {
        if recipients.is_empty() || recipients.len() > self.limits.selector_entries {
            return Err(Error::Denied);
        }
        recipients
            .iter()
            .map(|id| {
                gate.registry
                    .representative(id)
                    .filter(|r| !r.lifecycle.terminal())
                    .map(|r| r.principal.clone())
                    .ok_or(Error::Denied)
            })
            .collect()
    }

    pub fn review_draft(
        &mut self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        key: &str,
        draft: ReviewDraft,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        self.human(gate, human, &draft.representative)?;
        let (digest, old) = self.retry(&human.caller, "review", key, &draft)?;
        if let Some(old) = old {
            return Ok(old);
        }
        self.text(&draft.pin.id.0)?;
        self.text(&draft.text)?;
        let attribution_names: Vec<_> = match &draft.attribution {
            Attribution::Known(names) | Attribution::Joint(names) => {
                names.iter().map(|id| &id.0).collect()
            }
            Attribution::Disputed(pins) => pins.iter().map(|pin| &pin.id.0).collect(),
            Attribution::Unknown => Vec::new(),
        };
        if attribution_names.len() > self.limits.selector_entries {
            return Err(Error::Limit);
        }
        for name in attribution_names {
            self.text(name)?;
        }
        if draft.pin.version != Version(1)
            || draft.expires_at.domain != gate.now.domain
            || draft.expires_at.value <= gate.now.value
        {
            return Err(Error::Invalid);
        }
        if self.messaging.reviews.contains_key(&draft.pin.id) {
            return Err(Error::Denied);
        }
        if self.messaging.reviews.len() >= self.limits.reviews {
            return Err(Error::Limit);
        }
        let sender = gate
            .registry
            .representative(&draft.representative)
            .ok_or(Error::Denied)?;
        let context = self.prepare_context(
            gate,
            &sender.actor,
            &sender.id,
            &draft.purpose,
            draft.sources.clone(),
        )?;
        let audience = self.recipients(gate, &draft.recipients)?;
        let closure = self.closure(&draft.sources)?;
        let mut resources = BTreeSet::from([draft.resource.clone()]);
        for source in closure.values() {
            let policy = self.policy(source)?;
            // A human may release their own private idea, but cannot use that
            // approval to declassify another principal's restricted evidence.
            if policy.owner != human.principal && !audience.is_subset(&policy.disclose_to) {
                return Err(Error::Denied);
            }
            resources.insert(source.resource.clone());
        }
        Self::access(
            gate,
            &sender.actor,
            &sender.id,
            Operation::Disclose,
            resources,
            audience,
            &draft.purpose,
        )?;
        self.reserve_cleanup(1)?;
        let pin = draft.pin.clone();
        self.messaging.reviews.insert(
            pin.id.clone(),
            TextReview {
                draft,
                human: human.caller.clone(),
                context,
                revoked: false,
            },
        );
        let receipt = self.record(&human.caller, "review", key, digest, pin, gate.now);
        Ok(receipt)
    }

    pub fn revoke_review(
        &mut self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        key: &str,
        pin: Pin,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        let review = self.messaging.reviews.get(&pin.id).ok_or(Error::Denied)?;
        self.human(gate, human, &review.draft.representative)?;
        if review.human != human.caller {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(&human.caller, "revoke_review", key, &pin)?;
        if let Some(old) = old {
            return Ok(old);
        }
        if review.draft.pin != pin {
            return Err(Error::Stale);
        }
        if review.revoked {
            self.reserve_cleanup(0)?;
        }
        self.messaging
            .reviews
            .get_mut(&pin.id)
            .ok_or(Error::Denied)?
            .revoked = true;
        let receipt = self.record(&human.caller, "revoke_review", key, digest, pin, gate.now);
        Ok(receipt)
    }

    pub fn put_catalog(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        catalog: QuestionCatalog,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        if !gate.authority.can_issue(&catalog.owner, caller) {
            return Err(Error::Denied);
        }
        if self
            .messaging
            .catalogs
            .get(&catalog.pin.id)
            .is_some_and(|c| c.owner != catalog.owner || c.session != catalog.session)
        {
            return Err(Error::Denied);
        }
        let (digest, old) = self.retry(caller, "catalog", key, &catalog)?;
        if let Some(old) = old {
            return Ok(old);
        }
        let expected = self
            .messaging
            .catalogs
            .get(&catalog.pin.id)
            .map(|c| c.pin.version.next())
            .transpose()?
            .unwrap_or(Version(1));
        if catalog.pin.version != expected {
            return Err(Error::Stale);
        }
        if checked_count([catalog.questions.len(), catalog.recipients.len()])?
            > self.limits.selector_entries
            || (!self.messaging.catalogs.contains_key(&catalog.pin.id)
                && self.messaging.catalogs.len() >= self.limits.policies)
        {
            return Err(Error::Limit);
        }
        self.text(&catalog.pin.id.0)?;
        self.text(&catalog.session.0)?;
        let mut aliases = BTreeSet::new();
        for question in &catalog.questions {
            self.text(&question.text)?;
            self.text(&question.family)?;
            if question.aliases.len() > self.limits.selector_entries {
                return Err(Error::Limit);
            }
            for name in question
                .aliases
                .iter()
                .chain(std::iter::once(&question.name))
            {
                self.text(name)?;
                if name.trim().is_empty() || !aliases.insert(name.trim().to_lowercase()) {
                    return Err(Error::Invalid);
                }
            }
        }
        let pin = catalog.pin.clone();
        self.messaging.catalogs.insert(pin.id.clone(), catalog);
        let receipt = self.record(caller, "catalog", key, digest, pin, gate.now);
        Ok(receipt)
    }

    fn question(
        &self,
        pin: &Pin,
        name: &str,
    ) -> Result<(&QuestionCatalog, &CatalogQuestion), Error> {
        let catalog = self
            .messaging
            .catalogs
            .get(&pin.id)
            .filter(|c| &c.pin == pin)
            .ok_or(Error::Denied)?;
        let normalized = name.trim().to_lowercase();
        let question = catalog
            .questions
            .iter()
            .find(|q| {
                q.name.trim().to_lowercase() == normalized
                    || q.aliases
                        .iter()
                        .any(|a| a.trim().to_lowercase() == normalized)
            })
            .ok_or(Error::Denied)?;
        if question.precision > catalog.max_precision {
            return Err(Error::Denied);
        }
        Ok((catalog, question))
    }

    fn charge_query(
        &mut self,
        principal: &PrincipalRef,
        pin: &Pin,
        name: &str,
    ) -> Result<(), Error> {
        let (catalog, question) = self.question(pin, name)?;
        let usage: Vec<_> = self
            .messaging
            .queries
            .iter()
            .filter(|u| &u.principal == principal && u.session == catalog.session)
            .collect();
        let total: u64 = usage
            .iter()
            .try_fold(0u64, |n, u| n.checked_add(u.count).ok_or(Error::Limit))?;
        let family = usage
            .iter()
            .find(|u| u.family == question.family)
            .map_or(0, |u| u.count);
        if total >= catalog.max_queries || family >= catalog.max_per_family {
            return Err(Error::Limit);
        }
        let session = catalog.session.clone();
        let family = question.family.clone();
        if let Some(usage) = self
            .messaging
            .queries
            .iter_mut()
            .find(|u| &u.principal == principal && u.session == session && u.family == family)
        {
            usage.count = usage.count.checked_add(1).ok_or(Error::Limit)?;
        } else {
            self.messaging.queries.push(QueryUse {
                principal: principal.clone(),
                session,
                family,
                count: 1,
            });
        }
        Ok(())
    }

    /// Resolve only data already permitted for these exact recipients. This
    /// runs at send and again at delivery/cache serving, never just at drafting.
    fn outbound(
        &self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        command: &SendMessage,
    ) -> Result<GovernedOutbound, Error> {
        self.time(gate)?;
        let sender = self.actor(gate, caller, &command.sender)?;
        let audience = self.recipients(gate, &command.recipients)?;
        let content = match &command.content {
            OutboundContent::Protocol(notice) => match &notice.payload {
                Some(payload) if matches!(payload.as_ref(), OutboundContent::Protocol(_)) => {
                    return Err(Error::Denied);
                }
                Some(payload) => payload.as_ref(),
                None => &command.content,
            },
            content => content,
        };
        if command.route == MessageRoute::TargetedInquiry
            && !matches!(content, OutboundContent::Question { .. })
        {
            return Err(Error::Denied);
        }
        let (text, attribution, pins, reviewed) = match content {
            OutboundContent::Protocol(notice) => (
                serde_json::to_string(notice).map_err(|_| Error::Invalid)?,
                Attribution::Unknown,
                Vec::new(),
                false,
            ),
            OutboundContent::Source(pin) => {
                let ticket = self.prepare_context(
                    gate,
                    caller,
                    &command.sender,
                    &command.purpose,
                    vec![pin.clone()],
                )?;
                let projection = self.serve_context(gate, caller, &ticket)?;
                (
                    projection.items[0].text.clone(),
                    Attribution::Unknown,
                    vec![pin.clone()],
                    false,
                )
            }
            OutboundContent::Reviewed(pin) => {
                let review = self.messaging.reviews.get(&pin.id).ok_or(Error::Denied)?;
                let draft = &review.draft;
                if review.revoked
                    || &draft.pin != pin
                    || draft.representative != command.sender
                    || draft.recipients != command.recipients
                    || draft.resource != command.resource
                    || draft.purpose != command.purpose
                    || draft.route != command.route
                    || draft.expires_at.domain != gate.now.domain
                    || gate.now.value >= draft.expires_at.value
                    || !gate.authority.can_issue(&sender.principal, &review.human)
                {
                    return Err(Error::Denied);
                }
                self.serve_context(gate, caller, &review.context)?;
                (
                    draft.text.clone(),
                    draft.attribution.clone(),
                    draft.sources.clone(),
                    true,
                )
            }
            OutboundContent::Question { catalog, name } => {
                if command.route != MessageRoute::TargetedInquiry {
                    return Err(Error::Denied);
                }
                let (c, q) = self.question(catalog, name)?;
                if matches!(&command.content, OutboundContent::Protocol(notice)
                    if notice.operation != ExchangeOperation::Ask || notice.session != c.session)
                {
                    return Err(Error::Denied);
                }
                if c.resource != command.resource
                    || c.purpose != command.purpose
                    || !audience.is_subset(&c.recipients)
                {
                    return Err(Error::Denied);
                }
                (q.text.clone(), Attribution::Unknown, Vec::new(), false)
            }
        };
        let closure = self.closure(&pins)?;
        let mut resources = BTreeSet::from([command.resource.clone()]);
        let mut policies = BTreeMap::new();
        for source in closure.values() {
            let policy = self.policy(source)?;
            if !(audience.is_subset(&policy.disclose_to)
                || reviewed && policy.owner == sender.principal)
            {
                return Err(Error::Denied);
            }
            resources.insert(source.resource.clone());
            policies.insert(policy.pin.id.clone(), policy.pin.version);
        }
        let authority = Self::access(
            gate,
            caller,
            &command.sender,
            Operation::Disclose,
            resources,
            audience.clone(),
            &command.purpose,
        )?;
        Self::access(
            gate,
            caller,
            &command.sender,
            match &command.content {
                OutboundContent::Protocol(notice) => exchange_capability(&notice.operation),
                _ => match command.route {
                    MessageRoute::TargetedInquiry => Operation::Inquire,
                    MessageRoute::SharedContribution => Operation::Contribute,
                },
            },
            BTreeSet::from([command.resource.clone()]),
            audience,
            &command.purpose,
        )?;
        Ok((text, attribution, authority, policies))
    }

    pub fn send(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        command: SendMessage,
    ) -> Result<InformationReceipt, Error> {
        if matches!(command.content, OutboundContent::Protocol(_)) {
            return Err(Error::Denied);
        }
        self.send_checked(gate, caller, key, command, |_| Ok(()))
    }

    /// Perform every fallible protocol check before publishing to mailboxes.
    pub(crate) fn send_notice(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        command: SendMessage,
        max_bytes: usize,
        offer: Option<&OfferTerms>,
    ) -> Result<(), Error> {
        if !matches!(command.content, OutboundContent::Protocol(_)) {
            return Err(Error::Invalid);
        }
        let key = command.id.0.clone();
        self.send_checked(gate, caller, &key, command, |text| {
            if text.len() > max_bytes {
                return Err(Error::Limit);
            }
            if let Some(expected) = offer {
                let permitted: OfferTerms = decode(text.as_bytes(), max_bytes)?;
                if &permitted != expected {
                    return Err(Error::Denied);
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    fn send_checked(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        key: &str,
        command: SendMessage,
        validate: impl FnOnce(&str) -> Result<(), Error>,
    ) -> Result<InformationReceipt, Error> {
        self.time(gate)?;
        let sender = self.actor(gate, caller, &command.sender)?;
        let (digest, old) = self.retry(caller, "send", key, &command)?;
        if let Some(old) = old {
            if matches!(command.content, OutboundContent::Protocol(_)) {
                validate(&self.sent_content(gate, &command.sender, &command.id)?)?;
            }
            return Ok(old);
        }
        self.text(&command.id.0)?;
        // Caller-supplied IDs are private retry labels, not an unreviewed text
        // channel to recipients. Scope collisions to the authenticated sender.
        let identity = serde_json::to_vec(&(caller, &command.id)).map_err(|_| Error::Invalid)?;
        let message_key = ObjectId(format!("{:x}", Sha256::digest(identity)));
        if self.messaging.messages.contains_key(&message_key) {
            return Err(Error::Denied);
        }
        if self.messaging.messages.len() >= self.limits.messages {
            return Err(Error::Limit);
        }
        let (text, _, authority, policies) = self.outbound(gate, caller, &command)?;
        validate(&text)?;
        for recipient in &command.recipients {
            let mailbox = self.messaging.mailboxes.get(recipient);
            let pending = mailbox.map_or(0, |m| {
                m.messages
                    .len()
                    .saturating_sub(usize::try_from(m.consumed).unwrap_or(usize::MAX))
            });
            if pending >= self.limits.mailbox_pending {
                return Err(Error::Limit);
            }
        }
        let content = match &command.content {
            OutboundContent::Protocol(notice) => {
                notice.payload.as_deref().unwrap_or(&command.content)
            }
            content => content,
        };
        if let OutboundContent::Question { catalog, name } = content {
            self.charge_query(&sender.principal, catalog, name)?;
        }
        // Query charging is the last fallible step.
        for recipient in &command.recipients {
            self.messaging
                .mailboxes
                .entry(recipient.clone())
                .or_insert_with(|| Mailbox {
                    consumed: 0,
                    messages: Vec::new(),
                })
                .messages
                .push(message_key.clone());
            self.wakes.insert(recipient.clone());
        }
        let pin = Pin {
            id: command.id.clone(),
            version: Version(1),
        };
        self.messaging.messages.insert(
            message_key,
            Message {
                command,
                principal: sender.principal.clone(),
                authority,
                policies,
                at: gate.now.clone(),
            },
        );
        let receipt = self.record(caller, "send", key, digest, pin, gate.now);
        Ok(receipt)
    }

    /// Revalidate a stored disclosure at a later protocol or commitment boundary.
    /// Only crate-owned checked transitions may inspect another sender's receipt.
    pub(crate) fn sent_content(
        &self,
        gate: &InformationGate<'_>,
        sender: &RepresentativeId,
        id: &ObjectId,
    ) -> Result<String, Error> {
        let actor = &gate
            .registry
            .representative(sender)
            .ok_or(Error::Denied)?
            .actor;
        let identity = serde_json::to_vec(&(actor, id)).map_err(|_| Error::Invalid)?;
        let key = ObjectId(format!("{:x}", Sha256::digest(identity)));
        let message = self.messaging.messages.get(&key).ok_or(Error::Denied)?;
        let (text, _, authority, policies) = self.outbound(gate, actor, &message.command)?;
        if authority != message.authority || policies != message.policies {
            return Err(Error::Denied);
        }
        Ok(text)
    }

    pub(crate) fn sent_credit(
        &self,
        gate: &InformationGate<'_>,
        sender: &RepresentativeId,
        id: &ObjectId,
    ) -> Result<PublicationCredit, Error> {
        self.sent_content(gate, sender, id)?;
        let actor = &gate
            .registry
            .representative(sender)
            .ok_or(Error::Denied)?
            .actor;
        let key = ObjectId(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(actor, id)).map_err(|_| Error::Invalid)?)
        ));
        let message = self.messaging.messages.get(&key).ok_or(Error::Denied)?;
        let content = match &message.command.content {
            OutboundContent::Protocol(n) => n.payload.as_deref().ok_or(Error::Denied)?,
            c => c,
        };
        let mut credit = PublicationCredit {
            attribution: Attribution::Unknown,
            reviewed: false,
            human_origins: vec![],
        };
        if let OutboundContent::Reviewed(pin) = content {
            let review = self.messaging.reviews.get(&pin.id).ok_or(Error::Denied)?;
            credit.attribution = review.draft.attribution.clone();
            credit.reviewed = true;
            for source in self.closure(&review.draft.sources)?.values() {
                if let SourceKind::HumanInteraction { human, kind } = &source.kind {
                    credit.human_origins.push((human.clone(), kind.clone()));
                }
            }
        }
        Ok(credit)
    }

    pub(crate) fn pending_protocol(
        &self,
        session: &ObjectId,
        recipient: &RepresentativeId,
    ) -> usize {
        let Some(mailbox) = self.messaging.mailboxes.get(recipient) else {
            return 0;
        };
        mailbox.messages.iter()
            .skip(usize::try_from(mailbox.consumed).unwrap_or(usize::MAX))
            .filter_map(|id| self.messaging.messages.get(id))
            .filter(|message| matches!(&message.command.content, OutboundContent::Protocol(notice) if &notice.session == session))
            .count()
    }

    pub fn inbox(
        &self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        recipient: &RepresentativeId,
        purpose: &Purpose,
    ) -> Result<Vec<MessageProjection>, Error> {
        self.time(gate)?;
        self.actor(gate, caller, recipient)?;
        Self::access(
            gate,
            caller,
            recipient,
            Operation::Read,
            BTreeSet::new(),
            BTreeSet::new(),
            purpose,
        )?;
        let Some(mailbox) = self.messaging.mailboxes.get(recipient) else {
            return Ok(Vec::new());
        };
        let mut projection = Vec::new();
        let mut bytes = 0usize;
        for (i, id) in mailbox
            .messages
            .iter()
            .enumerate()
            .skip(usize::try_from(mailbox.consumed).unwrap_or(usize::MAX))
        {
            let m = self.messaging.messages.get(id).ok_or(Error::Denied)?;
            if &m.command.purpose != purpose {
                continue;
            }
            let Some((text, attribution)) = self.delivery(gate, recipient, m) else {
                continue;
            };
            bytes = bytes.checked_add(text.len()).ok_or(Error::Limit)?;
            if bytes > self.limits.context_bytes {
                break;
            }
            let sequence = (i as u64).checked_add(1).ok_or(Error::Limit)?;
            projection.push(MessageProjection {
                id: ObjectId(format!("delivery.{}.{}", recipient.0, sequence)),
                sequence,
                sender: m.command.sender.clone(),
                principal: m.principal.clone(),
                route: m.command.route.clone(),
                text,
                attribution,
            });
        }
        Ok(projection)
    }

    // Always evaluate visibility for the delivery's own purpose. Filtering
    // an inbox by a different purpose must never make readable mail disposable.
    fn delivery(
        &self,
        gate: &InformationGate<'_>,
        recipient: &RepresentativeId,
        message: &Message,
    ) -> Option<(String, Attribution)> {
        let command = &message.command;
        let reader = gate.registry.representative(recipient)?;
        Self::access(
            gate,
            &reader.actor,
            recipient,
            Operation::Read,
            BTreeSet::from([command.resource.clone()]),
            BTreeSet::new(),
            &command.purpose,
        )
        .ok()?;
        let sender = gate.registry.representative(&command.sender)?;
        let (text, attribution, authority, policies) =
            self.outbound(gate, &sender.actor, command).ok()?;
        (authority == message.authority && policies == message.policies)
            .then_some((text, attribution))
    }

    /// Host-only cleanup when a mailbox has no visible delivery to acknowledge.
    /// Permanently retire the hidden prefix without returning any message bodies.
    /// Call only when the host intends to discard currently unavailable mail.
    pub fn retire_hidden(
        &mut self,
        gate: &InformationGate<'_>,
        recipient: &RepresentativeId,
    ) -> Result<usize, Error> {
        self.time(gate)?;
        gate.registry
            .chain(recipient, gate.authority, gate.now, true)?;
        let Some(mailbox) = self.messaging.mailboxes.get(recipient) else {
            return Ok(0);
        };
        let start = usize::try_from(mailbox.consumed).map_err(|_| Error::Limit)?;
        let mut end = start;
        for id in mailbox.messages.get(start..).ok_or(Error::Invalid)? {
            let message = self.messaging.messages.get(id).ok_or(Error::Invalid)?;
            if self.delivery(gate, recipient, message).is_some() {
                break;
            }
            end = end.checked_add(1).ok_or(Error::Limit)?;
        }
        if end != start {
            self.messaging
                .mailboxes
                .get_mut(recipient)
                .ok_or(Error::Invalid)?
                .consumed = u64::try_from(end).map_err(|_| Error::Limit)?;
            self.clock = gate.now.clone();
        }
        end.checked_sub(start).ok_or(Error::Invalid)
    }

    /// Acknowledge the next visible sequence. Only hidden deliveries for the
    /// same purpose may precede it. Repeated acknowledgements have no effect.
    pub fn consume(
        &mut self,
        gate: &InformationGate<'_>,
        caller: &CallerId,
        recipient: &RepresentativeId,
        purpose: &Purpose,
        sequence: u64,
    ) -> Result<(), Error> {
        self.time(gate)?;
        self.actor(gate, caller, recipient)?;
        Self::access(
            gate,
            caller,
            recipient,
            Operation::Read,
            BTreeSet::new(),
            BTreeSet::new(),
            purpose,
        )?;
        let mailbox = self
            .messaging
            .mailboxes
            .get(recipient)
            .ok_or(Error::Denied)?;
        if sequence <= mailbox.consumed {
            return Ok(());
        }
        let start = usize::try_from(mailbox.consumed).map_err(|_| Error::Limit)?;
        let end = usize::try_from(sequence).map_err(|_| Error::Stale)?;
        let (last, preceding) = mailbox
            .messages
            .get(start..end)
            .and_then(|ids| ids.split_last())
            .ok_or(Error::Stale)?;
        for id in preceding {
            let message = self.messaging.messages.get(id).ok_or(Error::Invalid)?;
            if &message.command.purpose != purpose
                || self.delivery(gate, recipient, message).is_some()
            {
                return Err(Error::Stale);
            }
        }
        let message = self.messaging.messages.get(last).ok_or(Error::Invalid)?;
        if &message.command.purpose != purpose || self.delivery(gate, recipient, message).is_none()
        {
            return Err(Error::Denied);
        }
        self.messaging
            .mailboxes
            .get_mut(recipient)
            .ok_or(Error::Denied)?
            .consumed = sequence;
        self.clock = gate.now.clone();
        Ok(())
    }
}
