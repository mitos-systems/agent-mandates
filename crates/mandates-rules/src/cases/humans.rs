//! Human intent has its own authenticated path. No CaseArtifact variant or
//! consensus report can impersonate a human position or a made decision.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PositionBinding {
    principal: PrincipalRef,
    human: CallerId,
    representative: RepresentativeId,
    source: Pin,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct StoredDecision {
    pub(super) record: DecisionRecord,
    review: DecisionReview,
    principal: PrincipalRef,
    pub(super) audience: BTreeSet<RepresentativeId>,
    digest: [u8; 32],
    key_digest: [u8; 32],
}

impl CaseWorkspace {
    /// Bind an explicit private human preference to this case without copying
    /// its text into shared state. Input remains possible while the agent waits.
    pub fn record_position(
        &mut self,
        gate: &InformationGate<'_>,
        information: &InformationSpace,
        human: &AuthenticatedHuman,
        representative: &RepresentativeId,
        source: Pin,
    ) -> Result<Pin, Error> {
        self.case_time(gate)?;
        let definition = self.definitions.last().ok_or(Error::Denied)?;
        if !definition
            .header
            .participants
            .iter()
            .any(|p| p.principal == human.principal && p.representatives.contains(representative))
        {
            return Err(Error::Denied);
        }
        let history = information.personal_history(gate, human, representative, &source.id)?;
        let last = history.last().ok_or(Error::Denied)?;
        if last.source != source {
            return Err(Error::Stale);
        }
        if !matches!(&last.kind, SourceKind::HumanInteraction { human: author, kind: HumanInteractionKind::ChangedPreference | HumanInteractionKind::Correction } if author == &human.caller)
        {
            return Err(Error::Denied);
        }
        let binding = PositionBinding {
            principal: human.principal.clone(),
            human: human.caller.clone(),
            representative: representative.clone(),
            source: source.clone(),
        };
        if self
            .positions
            .iter()
            .rev()
            .find(|p| p.principal == human.principal)
            == Some(&binding)
        {
            return Ok(source);
        }
        if self.positions.len() >= self.graph.capacity() {
            return Err(Error::Limit);
        }
        self.positions.push(binding);
        self.governance_clock = Some(gate.now.clone());
        Ok(source)
    }

    /// Only the human's own representative can project the preference into its
    /// private reasoning. It is never included in header() or consensus().
    pub fn agent_position(
        &self,
        access: &CaseAccess<'_, '_>,
    ) -> Result<Option<HumanPosition>, Error> {
        let definition = self.authorize_case(access)?;
        let rep = access
            .gate
            .registry
            .representative(access.reader)
            .ok_or(Error::Denied)?;
        let Some(binding) = self
            .positions
            .iter()
            .rev()
            .find(|p| p.principal == rep.principal)
        else {
            return Ok(None);
        };
        if binding.representative != *access.reader {
            return Err(Error::Denied);
        }
        let ticket = access.information.prepare_context(
            access.gate,
            access.caller,
            access.reader,
            &definition.purpose,
            vec![binding.source.clone()],
        )?;
        let context = access
            .information
            .serve_context(access.gate, access.caller, &ticket)?;
        let item = context
            .items
            .iter()
            .find(|i| i.source == binding.source)
            .ok_or(Error::Denied)?;
        if !matches!(&item.kind, SourceKind::HumanInteraction { human, .. } if human == &binding.human)
        {
            return Err(Error::Denied);
        }
        Ok(Some(HumanPosition {
            pin: binding.source.clone(),
            human: binding.human.clone(),
            contribution: binding.source.clone(),
            preference: item.text.clone(),
        }))
    }

    /// The authenticated human can inspect their own position while the agent
    /// is paused. A newer unbound correction prevents serving old intent as current.
    pub fn human_position(
        &self,
        gate: &InformationGate<'_>,
        information: &InformationSpace,
        human: &AuthenticatedHuman,
    ) -> Result<Option<HumanPosition>, Error> {
        self.case_time(gate)?;
        if !gate.authority.can_issue(&human.principal, &human.caller)
            || !self.definitions.last().is_some_and(|d| {
                d.header
                    .participants
                    .iter()
                    .any(|p| p.principal == human.principal)
            })
        {
            return Err(Error::Denied);
        }
        let Some(binding) = self
            .positions
            .iter()
            .rev()
            .find(|p| p.principal == human.principal)
        else {
            return Ok(None);
        };
        let history = information.personal_history(
            gate,
            human,
            &binding.representative,
            &binding.source.id,
        )?;
        let item = history.last().ok_or(Error::Denied)?;
        if item.source != binding.source {
            return Err(Error::Stale);
        }
        Ok(Some(HumanPosition {
            pin: binding.source.clone(),
            human: binding.human.clone(),
            contribution: binding.source.clone(),
            preference: item.text.clone(),
        }))
    }

    fn decision_human(
        &self,
        access: &CaseAccess<'_, '_>,
        human: &AuthenticatedHuman,
    ) -> Result<Version, Error> {
        let definition = self.authorize_case(access)?;
        let rep = access
            .gate
            .registry
            .representative(access.reader)
            .ok_or(Error::Denied)?;
        if rep.principal != human.principal
            || !access
                .gate
                .authority
                .can_issue(&human.principal, &human.caller)
            || !definition
                .header
                .policy
                .decision_authority
                .contains(&human.caller)
        {
            return Err(Error::Denied);
        }
        Ok(access
            .gate
            .authority
            .principals
            .get(&human.principal)
            .ok_or(Error::Denied)?
            .version)
    }

    /// Build exactly what the human is deciding. No approval is inferred from
    /// preparing, reading, or reaching consensus on this projection.
    pub fn prepare_decision(
        &self,
        access: &CaseAccess<'_, '_>,
        human: &AuthenticatedHuman,
        recommendation: &Pin,
        selected: Vec<Pin>,
    ) -> Result<DecisionReview, Error> {
        let issuance_version = self.decision_human(access, human)?;
        let definition = self.authorize_case(access)?;
        if access.gate.now.value >= definition.header.deadline.value {
            return Err(Error::Stale);
        }
        if selected.is_empty()
            || selected
                .iter()
                .map(|p| &p.id)
                .collect::<BTreeSet<_>>()
                .len()
                != selected.len()
        {
            return Err(Error::Invalid);
        }
        let rec = self.view(access, recommendation)?;
        if !rec.current {
            return Err(Error::Stale);
        }
        if !matches!(rec.document.artifact, CaseArtifact::Recommendation(_)) {
            return Err(Error::Invalid);
        }
        let consensus = self.consensus(access, recommendation)?;
        let mut dependencies = BTreeSet::from([recommendation.clone()]);
        let mut alternatives = Vec::new();
        let mut unresolved = rec.unresolved;
        let audience: BTreeSet<_> = definition
            .header
            .participants
            .iter()
            .flat_map(|p| p.representatives.iter().cloned())
            .collect();
        for entry in self.entries.values().filter_map(|v| v.last()) {
            if !audience.is_subset(&entry.audience) {
                continue;
            }
            if !matches!(entry.document.artifact, CaseArtifact::Alternative(_)) {
                continue;
            }
            let pin = entry.document.artifact.pin();
            let Ok(view) = self.view(access, pin) else {
                continue;
            };
            if !view.current {
                continue;
            }
            alternatives.push(pin.clone());
            dependencies.insert(pin.clone());
            unresolved.extend(view.unresolved);
        }
        if !selected.iter().all(|p| alternatives.contains(p)) {
            return Err(Error::Denied);
        }
        for assessment in &consensus.assessments {
            let view = self.view(access, assessment)?;
            if view.current {
                dependencies.insert(assessment.clone());
            }
            unresolved.extend(view.unresolved);
        }
        let dependencies = self.graph.closure(&dependencies)?;
        Ok(DecisionReview {
            human: human.caller.clone(),
            issuance_version,
            case: definition.header.pin.clone(),
            policy: definition.header.policy.pin.clone(),
            recommendation: recommendation.clone(),
            selected,
            alternatives,
            dependencies,
            consensus,
            unresolved,
            previous_decision: self.decisions.last().map(|d| d.record.pin.clone()),
        })
    }

    /// Record an explicit human decision, including a choice despite dissent.
    /// This grants neither an execution mandate nor reservation/dispatch rights.
    pub fn decide(
        &mut self,
        access: &CaseAccess<'_, '_>,
        human: &AuthenticatedHuman,
        key: &str,
        request: MakeDecision,
    ) -> Result<Pin, Error> {
        self.decision_human(access, human)?;
        if key.is_empty() || key.len() > 4096 {
            return Err(Error::Invalid);
        }
        let key_digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(&human.caller, key)).map_err(|_| Error::Invalid)?)
                .into();
        let bytes = serde_json::to_vec(&request).map_err(|_| Error::Invalid)?;
        if bytes.len() > MAX_CASE_HEADER_BYTES {
            return Err(Error::Limit);
        }
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        if let Some(old) = self.decisions.iter().find(|d| d.key_digest == key_digest) {
            if old.principal != human.principal
                || old.record.human != human.caller
                || old.digest != digest
            {
                return Err(Error::Conflict);
            }
            return Ok(old.record.pin.clone());
        }
        let current = self.prepare_decision(
            access,
            human,
            &request.review.recommendation,
            request.review.selected.clone(),
        )?;
        if current != request.review {
            return Err(Error::Stale);
        }
        if request.supersedes != current.previous_decision || request.rationale.trim().is_empty() {
            return Err(Error::Invalid);
        }
        let id = (0..self.graph.capacity())
            .map_while(|n| {
                let sequence = self.decisions.len().checked_add(n)?.checked_add(1)?;
                Some(ObjectId(format!(
                    "{}.decision.{}",
                    self.case.id.0, sequence
                )))
            })
            .find(|id| self.graph.head(id).is_none())
            .ok_or(Error::Limit)?;
        let pin = Pin {
            id,
            version: Version(1),
        };
        let CaseArtifact::Recommendation(recommendation) =
            &self.entry(&current.recommendation)?.document.artifact
        else {
            return Err(Error::Invalid);
        };
        let dissent: Vec<_> = current.consensus.assessments.iter().filter(|pin| {
            self.entry(pin).is_ok_and(|e| matches!(&e.document.artifact, CaseArtifact::Assessment(a) if matches!(a.status, AssessmentStatus::Objection | AssessmentStatus::ConditionalSupport)))
        }).cloned().collect();
        let material_evidence = current
            .dependencies
            .iter()
            .filter(|pin| {
                self.entry(pin)
                    .is_ok_and(|e| matches!(e.document.artifact, CaseArtifact::Evidence(_)))
            })
            .cloned()
            .collect();
        let overridden = current.selected != recommendation.alternatives
            || current.consensus.status != ConsensusStatus::QualifiedConsensus;
        let record = DecisionRecord {
            pin: pin.clone(),
            human: human.caller.clone(),
            authority: current.policy.clone(),
            recommendation: current.recommendation.clone(),
            selected: current.selected.clone(),
            alternatives: current.alternatives.clone(),
            material_evidence,
            rationale: request.rationale,
            dissent,
            overridden_recommendations: if overridden {
                vec![current.recommendation.clone()]
            } else {
                vec![]
            },
            at: access.gate.now.clone(),
            supersedes: request.supersedes,
        };
        let audience = self
            .authorize_case(access)?
            .header
            .participants
            .iter()
            .flat_map(|p| p.representatives.iter().cloned())
            .collect();
        self.graph.put(
            pin.clone(),
            current.dependencies.clone(),
            InvalidationMode::ReviewOnly,
            current.unresolved.clone(),
        )?;
        self.decisions.push(StoredDecision {
            record,
            review: current,
            principal: human.principal.clone(),
            audience,
            digest,
            key_digest,
        });
        self.governance_clock = Some(access.gate.now.clone());
        Ok(pin)
    }

    pub fn decision(&self, access: &CaseAccess<'_, '_>, pin: &Pin) -> Result<DecisionView, Error> {
        let definition = self.authorize_case(access)?;
        let stored = self
            .decisions
            .iter()
            .find(|d| &d.record.pin == pin)
            .ok_or(Error::Denied)?;
        if !stored.audience.contains(access.reader) {
            return Err(Error::Denied);
        }
        let mut review_required = !self.graph.current(pin)
            || self.entries.values().flatten().any(|e| matches!(&e.document.artifact, CaseArtifact::Outcome(review) if review.decision == *pin))
            || stored.review.case != definition.header.pin
            || !definition
                .header
                .policy
                .decision_authority
                .contains(&stored.record.human)
            || !access
                .gate
                .authority
                .can_issue(&stored.principal, &stored.record.human)
            || access
                .gate
                .authority
                .principals
                .get(&stored.principal)
                .is_none_or(|p| p.version != stored.review.issuance_version);
        for dependency in &stored.review.dependencies {
            review_required |= !self.view(access, dependency)?.current;
        }
        for assessment in &stored.review.consensus.assessments {
            self.view(access, assessment)?;
        }
        review_required |=
            self.consensus(access, &stored.review.recommendation)? != stored.review.consensus;
        let superseded_by = self
            .decisions
            .iter()
            .find(|d| d.record.supersedes.as_ref() == Some(pin))
            .map(|d| d.record.pin.clone());
        Ok(DecisionView {
            record: stored.record.clone(),
            reviewed: stored.review.clone(),
            review_required,
            superseded_by,
        })
    }
}
