use super::*;

/// Header metadata is bounded independently of the graph's revision budget.
pub const MAX_CASE_HEADER_BYTES: usize = 64 * 1024;

trait CheckDefinition {
    fn representatives(&self) -> BTreeSet<RepresentativeId>;
    fn validate(&self, gate: &InformationGate<'_>) -> Result<(), Error>;
}
impl CheckDefinition for CaseDefinition {
    fn representatives(&self) -> BTreeSet<RepresentativeId> {
        self.header
            .participants
            .iter()
            .flat_map(|p| p.representatives.iter().cloned())
            .collect()
    }

    fn validate(&self, gate: &InformationGate<'_>) -> Result<(), Error> {
        if serde_json::to_vec(self).map_err(|_| Error::Invalid)?.len() > MAX_CASE_HEADER_BYTES {
            return Err(Error::Limit);
        }
        let h = &self.header;
        let principals: BTreeSet<_> = h.participants.iter().map(|p| p.principal.clone()).collect();
        if h.question.trim().is_empty()
            || h.objectives.is_empty()
            || h.closure_criteria.is_empty()
            || h.participants.is_empty()
            || principals.len() != h.participants.len()
            || h.policy.required.is_empty()
            || !h.policy.required.is_subset(&principals)
            || h.policy.decision_authority.is_empty()
            || h.policy
                .quorum
                .is_some_and(|q| q == 0 || q > h.policy.required.len())
            || !h.alternatives.is_empty()
            || !h.investigations.is_empty()
            || !h.recommendations.is_empty()
            || !h.decisions.is_empty()
        {
            return Err(Error::Invalid);
        }
        if h.deadline.domain != gate.now.domain {
            return Err(Error::Clock);
        }
        if h.deadline.value <= gate.now.value {
            return Err(Error::Stale);
        }
        let mut seen = BTreeSet::new();
        for participant in &h.participants {
            if participant.representatives.is_empty() {
                return Err(Error::Invalid);
            }
            for rep in &participant.representatives {
                let r = gate.registry.representative(rep).ok_or(Error::Denied)?;
                if r.principal != participant.principal || !seen.insert(rep) {
                    return Err(Error::Denied);
                }
            }
        }
        Ok(())
    }
}

impl CaseWorkspace {
    pub(crate) fn work_scope(&self, access: &CaseAccess<'_, '_>) -> Result<AccessRequest, Error> {
        let d = self.authorize_case(access)?;
        Ok(AccessRequest {
            operation: Operation::Investigate,
            resources: BTreeSet::from([d.resource.clone()]),
            recipients: d
                .header
                .participants
                .iter()
                .map(|p| p.principal.clone())
                .collect(),
            purpose: d.purpose.clone(),
            amounts: BTreeMap::new(),
        })
    }
    /// Shared work can only copy references visible to the entire case roster.
    pub(crate) fn work_reference(
        &self,
        access: &CaseAccess<'_, '_>,
        pin: &Pin,
    ) -> Result<CaseArtifactView, Error> {
        let definition = self.authorize_case(access)?;
        if !definition
            .representatives()
            .is_subset(&self.entry(pin)?.audience)
        {
            return Err(Error::Denied);
        }
        self.view(access, pin)
    }

    /// A versioned, owner-authorized header transition. Historical artifact lists
    /// are computed by header(); callers must leave those input lists empty.
    pub fn configure(
        &mut self,
        gate: &InformationGate<'_>,
        human: &AuthenticatedHuman,
        definition: CaseDefinition,
    ) -> Result<Pin, Error> {
        self.case_time(gate)?;
        if human.principal != definition.owner {
            return Err(Error::Denied);
        }
        if !gate.authority.can_issue(&definition.owner, &human.caller) {
            return Err(Error::Denied);
        }
        definition.validate(gate)?;
        let h = &definition.header;
        if h.pin.id != self.case.id {
            return Err(Error::Invalid);
        }
        if self.definitions.last() == Some(&definition) {
            return Ok(h.pin.clone());
        }
        if self.definitions.len() >= self.graph.capacity() {
            return Err(Error::Limit);
        }
        if let Some(old) = self.definitions.last() {
            if old.owner != definition.owner
                || old.resource != definition.resource
                || old.purpose != definition.purpose
            {
                return Err(Error::Denied);
            }
            if h.pin.version != old.header.pin.version.next()? {
                return Err(Error::Stale);
            }
            let roster_changed = h.participants != old.header.participants;
            check_revision(&h.roster, &old.header.roster, roster_changed)?;
            let mut old_policy = old.header.policy.clone();
            old_policy.pin = h.policy.pin.clone();
            check_revision(
                &h.policy.pin,
                &old.header.policy.pin,
                old_policy != h.policy,
            )?;
        } else if h.pin != self.case
            || h.roster.version != Version(1)
            || h.policy.pin.version != Version(1)
        {
            return Err(Error::Stale);
        }
        let audience = definition.representatives();
        for priority in h
            .priorities
            .iter()
            .chain(h.participants.iter().flat_map(|p| &p.likely_knowledge))
        {
            if !self.graph.current(priority) {
                return Err(Error::Stale);
            }
            if !audience.is_subset(&self.entry(priority)?.audience) {
                return Err(Error::Denied);
            }
        }
        let pin = h.pin.clone();
        self.definitions.push(definition);
        self.governance_clock = Some(gate.now.clone());
        Ok(pin)
    }

    pub(super) fn case_time(&self, gate: &InformationGate<'_>) -> Result<(), Error> {
        gate.registry.time(gate.now)?;
        if self
            .governance_clock
            .as_ref()
            .is_some_and(|t| t.domain != gate.now.domain || t.value > gate.now.value)
        {
            return Err(Error::Clock);
        }
        Ok(())
    }

    pub(super) fn authorize_case(
        &self,
        access: &CaseAccess<'_, '_>,
    ) -> Result<&CaseDefinition, Error> {
        self.case_time(access.gate)?;
        let d = self.definitions.last().ok_or(Error::Denied)?;
        if !d.representatives().contains(access.reader) {
            return Err(Error::Denied);
        }
        access.gate.registry.authorize(
            access.caller,
            access.gate.authority,
            access.gate.now,
            access.reader,
            &AccessRequest {
                operation: Operation::Read,
                resources: BTreeSet::from([d.resource.clone()]),
                recipients: BTreeSet::new(),
                purpose: d.purpose.clone(),
                amounts: BTreeMap::new(),
            },
        )?;
        Ok(d)
    }

    /// Shared header with authorized artifact references. No private metadata or
    /// inaccessible artifact identifiers are filled in from the backing store.
    pub fn header(&self, access: &CaseAccess<'_, '_>) -> Result<DecisionCase, Error> {
        let mut h = self.authorize_case(access)?.header.clone();
        for entry in self.entries.values().flat_map(|v| v.iter()) {
            let pin = entry.document.artifact.pin();
            if self.view(access, pin).is_err() {
                continue;
            }
            match entry.document.artifact {
                CaseArtifact::Alternative(_) => h.alternatives.push(pin.clone()),
                CaseArtifact::Recommendation(_) => h.recommendations.push(pin.clone()),
                CaseArtifact::Investigation(_) => h.investigations.push(pin.clone()),
                _ => {}
            }
        }
        for decision in &self.decisions {
            if self.decision(access, &decision.record.pin).is_ok() {
                h.decisions.push(decision.record.pin.clone());
            }
        }
        Ok(h)
    }

    pub(super) fn governance_current(&self, artifact: &CaseArtifact) -> bool {
        match artifact {
            CaseArtifact::Recommendation(v) => self.definitions.last().is_some_and(|d| {
                v.question == d.header.pin
                    && v.roster == d.header.roster
                    && v.policy == d.header.policy.pin
            }),
            CaseArtifact::Assessment(v) => self
                .definitions
                .last()
                .is_some_and(|d| v.roster == d.header.roster && v.policy == d.header.policy.pin),
            CaseArtifact::Resolution(v) => self
                .definitions
                .last()
                .is_some_and(|d| v.case == d.header.pin),
            _ => true,
        }
    }

    pub(super) fn check_governance(
        &self,
        access: &CaseAccess<'_, '_>,
        artifact: &CaseArtifact,
        publication: &crate::protocol::CasePublication,
    ) -> Result<(), Error> {
        let governed = matches!(
            artifact,
            CaseArtifact::Recommendation(_)
                | CaseArtifact::Assessment(_)
                | CaseArtifact::Resolution(_)
                | CaseArtifact::Investigation(_)
        );
        if self.definitions.is_empty() {
            return if governed { Err(Error::Denied) } else { Ok(()) };
        }
        let d = self.authorize_case(access)?;
        if publication.owner != d.owner
            || publication.resource != d.resource
            || publication.purpose != d.purpose
        {
            return Err(Error::Denied);
        }
        if publication.participants != d.representatives() {
            return Err(Error::Stale);
        }
        if access.gate.now.domain != d.header.deadline.domain {
            return Err(Error::Clock);
        }
        if access.gate.now.value >= d.header.deadline.value {
            return Err(Error::Stale);
        }
        if !governed {
            return Ok(());
        }
        if publication.audience != d.representatives() {
            return Err(Error::Denied);
        }
        if !self.governance_current(artifact) {
            return Err(Error::Stale);
        }
        match artifact {
            CaseArtifact::Investigation(v) => {
                if v.state != InvestigationState::Planned
                    || v.cursor != 0
                    || !v.wait_subscriptions.is_empty()
                    || v.completion.is_some()
                    || v.budget == 0
                    || v.expected_information.trim().is_empty()
                    || v.expected_impact.trim().is_empty()
                    || v.priority.trim().is_empty()
                {
                    return Err(Error::Invalid);
                }
                if v.deadline.domain != access.gate.now.domain {
                    return Err(Error::Clock);
                }
                if v.deadline.value <= access.gate.now.value
                    || v.deadline.value > d.header.deadline.value
                {
                    return Err(Error::Stale);
                }
                let human_method = matches!(
                    v.method,
                    InvestigationMethod::HumanInterview | InvestigationMethod::HumanJudgment
                );
                let valid_owner = d.header.participants.iter().any(|p| {
                    if human_method {
                        access.gate.authority.can_issue(&p.principal, &v.owner)
                    } else {
                        p.representatives.iter().any(|r| {
                            access
                                .gate
                                .registry
                                .representative(r)
                                .is_some_and(|r| r.actor == v.owner)
                        })
                    }
                });
                if !valid_owner {
                    return Err(Error::Denied);
                }
            }
            CaseArtifact::Recommendation(v) => {
                if v.alternatives.is_empty()
                    || !d
                        .header
                        .priorities
                        .iter()
                        .all(|p| v.dependencies.contains(p))
                {
                    return Err(Error::Invalid);
                }
                validate_conditions(&v.conditions)?;
                for option in &v.alternatives {
                    if !matches!(
                        self.entry(option)?.document.artifact,
                        CaseArtifact::Alternative(_)
                    ) {
                        return Err(Error::Invalid);
                    }
                }
                // One recommendation lineage per case question, not parallel
                // recommendations selected opportunistically by a facilitator.
                if self.entries.values().filter_map(|v| v.last()).any(|e| matches!(&e.document.artifact, CaseArtifact::Recommendation(old) if old.pin.id != v.pin.id)) { return Err(Error::Conflict); }
            }
            CaseArtifact::Assessment(v) => {
                let rep = access
                    .gate
                    .registry
                    .representative(access.reader)
                    .ok_or(Error::Denied)?;
                if v.representative != *access.reader
                    || v.principal != rep.principal
                    || !v.stale_because.is_empty()
                {
                    return Err(Error::Denied);
                }
                let CaseArtifact::Recommendation(rec) =
                    &self.entry(&v.recommendation)?.document.artifact
                else {
                    return Err(Error::Invalid);
                };
                if !self.governance_current(&CaseArtifact::Recommendation(rec.clone())) {
                    return Err(Error::Stale);
                }
                if v.reasons.is_empty()
                    || (v.status == AssessmentStatus::ConditionalSupport && v.conditions.is_empty())
                    || (v.status == AssessmentStatus::Support && !v.conditions.is_empty())
                {
                    return Err(Error::Invalid);
                }
                validate_conditions(&v.conditions)?;
                if self.entries.values().filter_map(|v| v.last()).any(|e| matches!(&e.document.artifact, CaseArtifact::Assessment(old) if old.principal == v.principal && old.pin.id != v.pin.id)) { return Err(Error::Conflict); }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn consensus(
        &self,
        access: &CaseAccess<'_, '_>,
        recommendation: &Pin,
    ) -> Result<ConsensusReport, Error> {
        let d = self.authorize_case(access)?;
        let view = self.view(access, recommendation)?;
        let CaseArtifact::Recommendation(_) = view.document.artifact else {
            return Err(Error::Invalid);
        };
        let mut report = ConsensusReport {
            recommendation: recommendation.clone(),
            status: ConsensusStatus::Incomplete,
            supporters: BTreeSet::new(),
            conditional: BTreeSet::new(),
            objections: BTreeSet::new(),
            abstentions: BTreeSet::new(),
            pending: d.header.policy.required.clone(),
            stale: BTreeSet::new(),
            missing_perspectives: d.header.policy.required_perspectives.clone(),
            unresolved: view.unresolved,
            assessments: vec![],
        };
        for entry in self.entries.values().filter_map(|v| v.last()) {
            let CaseArtifact::Assessment(a) = &entry.document.artifact else {
                continue;
            };
            if !d
                .header
                .participants
                .iter()
                .any(|p| p.principal == a.principal)
            {
                continue;
            }
            let Ok(assessment) = self.view(access, &a.pin) else {
                continue;
            };
            report.assessments.push(a.pin.clone());
            report.pending.remove(&a.principal);
            if !assessment.current || a.recommendation != *recommendation {
                report.stale.insert(a.principal.clone());
                continue;
            }
            match a.status {
                AssessmentStatus::Support if assessment.unresolved.is_empty() => {
                    report.supporters.insert(a.principal.clone());
                }
                AssessmentStatus::Support | AssessmentStatus::ConditionalSupport => {
                    report.conditional.insert(a.principal.clone());
                    report.unresolved.extend(assessment.unresolved);
                }
                AssessmentStatus::Objection => {
                    report.objections.insert(a.principal.clone());
                }
                AssessmentStatus::Abstention => {
                    report.abstentions.insert(a.principal.clone());
                }
                AssessmentStatus::Pending => {
                    report.pending.insert(a.principal.clone());
                }
            }
        }
        let willing: BTreeSet<_> = report
            .supporters
            .union(&report.conditional)
            .cloned()
            .collect();
        for participant in &d.header.participants {
            if willing.contains(&participant.principal) {
                for perspective in &participant.expertise {
                    report.missing_perspectives.remove(perspective);
                }
            }
        }
        let required = &d.header.policy.required;
        report.status = if !view.current || access.gate.now.value >= d.header.deadline.value {
            ConsensusStatus::Stale
        } else if d.header.policy.blocking_objections && !report.objections.is_empty() {
            ConsensusStatus::Blocked
        } else if report.missing_perspectives.is_empty()
            && required.is_subset(&report.supporters)
            && report.unresolved.is_empty()
        {
            ConsensusStatus::QualifiedConsensus
        } else if report.missing_perspectives.is_empty() && required.is_subset(&willing) {
            ConsensusStatus::ConditionalConsensus
        } else if report.missing_perspectives.is_empty()
            && d.header
                .policy
                .quorum
                .is_some_and(|q| report.supporters.intersection(required).count() >= q)
        {
            ConsensusStatus::QuorumSupported
        } else {
            ConsensusStatus::Incomplete
        };
        Ok(report)
    }
}

fn check_revision(new: &Pin, old: &Pin, changed: bool) -> Result<(), Error> {
    if new.id != old.id
        || new.version
            != if changed {
                old.version.next()?
            } else {
                old.version
            }
    {
        return Err(Error::Stale);
    }
    Ok(())
}

fn validate_conditions(conditions: &[Condition]) -> Result<(), Error> {
    if conditions
        .iter()
        .map(|c| &c.id)
        .collect::<BTreeSet<_>>()
        .len()
        != conditions.len()
        || conditions
            .iter()
            .any(|c| c.resolution_criteria.trim().is_empty())
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub(super) fn conditions(artifact: &CaseArtifact) -> &[Condition] {
    match artifact {
        CaseArtifact::Recommendation(v) => &v.conditions,
        CaseArtifact::Assessment(v) => &v.conditions,
        _ => &[],
    }
}
