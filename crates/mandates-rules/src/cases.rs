//! Typed case artifacts admitted from governed exchange publications. This is
//! authoritative host state, not a model projection or a decision/dispatch port.
//! Application meaning remains attributed claims, even after structural checks.

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod governance;
pub use governance::*;
mod resolution;
pub use resolution::*;
mod explanation;
mod humans;
mod outcomes;
pub use outcomes::*;

trait ArtifactDependencies {
    fn references(&self) -> (BTreeSet<Pin>, BTreeSet<String>);
    fn provenance(&self) -> Option<&Provenance>;
}
impl ArtifactDependencies for CaseArtifact {
    fn references(&self) -> (BTreeSet<Pin>, BTreeSet<String>) {
        let mut dependencies = BTreeSet::new();
        let mut unresolved = BTreeSet::new();
        match self {
            Self::Outcome(v) => {
                // Predictions and the decision are historical, not live graph
                // dependencies. Their exact versions are checked separately.
                dependencies.extend(v.observed.iter().cloned());
                dependencies.extend(v.provenance.source.iter().cloned());
            }
            Self::Evidence(v) => {
                dependencies.extend(v.dependencies.iter().cloned());
                dependencies.extend(v.provenance.source.iter().cloned());
                unresolved.extend(v.uncertainty.iter().cloned());
                match v.kind {
                    EvidenceKind::Hypothesis => {
                        unresolved.insert("Hypothesis requires validation".into());
                    }
                    EvidenceKind::InferredPreference => {
                        unresolved.insert("Inferred preference requires confirmation".into());
                    }
                    _ => {}
                }
            }
            Self::Interpretation(v) => {
                dependencies.insert(v.contribution.clone());
                dependencies.extend(v.provenance.source.iter().cloned());
                dependencies.extend(v.referents.iter().cloned());
                dependencies.extend(v.causal_assumptions.iter().cloned());
                dependencies.extend(v.alternatives.iter().cloned());
                unresolved.extend(v.uncertainty.iter().cloned());
            }
            Self::Constraint(v) => {
                dependencies.extend([v.source.clone(), v.interpretation.clone()]);
                match &v.adjustability {
                    Adjustability::Adjustable { conditions } => {
                        dependencies.extend(conditions.iter().cloned())
                    }
                    Adjustability::Unknown => {
                        unresolved.insert("Constraint adjustability is unknown".into());
                    }
                    Adjustability::Fixed => {}
                }
            }
            Self::Alternative(v) => {
                dependencies.extend(v.assumptions.iter().cloned());
                dependencies.extend(v.constraints.iter().cloned());
                unresolved.extend(v.unknowns.iter().cloned());
                for outcome in &v.outcomes {
                    dependencies.extend(outcome.evidence.iter().cloned());
                    if !outcome.uncertainty.is_empty() {
                        unresolved.insert(outcome.uncertainty.clone());
                    }
                }
                if v.resources.iter().any(|r| r.amount.is_none()) {
                    unresolved.insert("Resource quantity is unknown".into());
                }
            }
            Self::Recommendation(v) => {
                dependencies.extend(v.alternatives.iter().chain(&v.dependencies).cloned());
                unresolved.extend(v.unresolved.iter().cloned());
                for condition in &v.conditions {
                    dependencies.extend(condition.dependencies.iter().cloned());
                    unresolved.insert(condition.resolution_criteria.clone());
                }
            }
            Self::Assessment(v) => {
                dependencies.insert(v.recommendation.clone());
                dependencies.extend(v.dependencies.iter().cloned());
                for condition in &v.conditions {
                    dependencies.extend(condition.dependencies.iter().cloned());
                    unresolved.insert(condition.resolution_criteria.clone());
                }
            }
            Self::Resolution(v) => {
                dependencies.extend(v.evidence.iter().cloned());
                if v.finding != ResolutionFinding::Satisfied {
                    unresolved
                        .insert("Investigation did not satisfy the resolution criterion".into());
                }
            }
            Self::Investigation(v) => {
                dependencies.insert(v.question.clone());
                dependencies.extend(v.dependencies.iter().chain(&v.affected).cloned());
                unresolved.insert("Investigation plan is not a completion receipt".into());
            }
            Self::Contribution(v) => {
                dependencies.extend(v.lineage.iter().cloned());
                if let Attribution::Disputed(pins) = &v.attribution {
                    dependencies.extend(pins.iter().cloned());
                }
            }
        }
        (dependencies, unresolved)
    }

    fn provenance(&self) -> Option<&Provenance> {
        match self {
            Self::Evidence(v) => Some(&v.provenance),
            Self::Interpretation(v) => Some(&v.provenance),
            Self::Outcome(v) => Some(&v.provenance),
            _ => None,
        }
    }
}

/// Trusted host access bundle; no serialized identity is a credential.
pub struct CaseAccess<'a, 'g> {
    pub exchanges: &'a ExchangeBook,
    pub information: &'a InformationSpace,
    pub gate: &'a InformationGate<'g>,
    pub caller: &'a CallerId,
    pub reader: &'a RepresentativeId,
    pub verification: Option<&'a VerificationAuthority>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Handover {
    approved_by: CallerId,
    case: Pin,
    previous: Pin,
    at: TimePoint,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CaseEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handover: Option<Handover>,
    document: CaseDocument,
    session: ObjectId,
    publication: Pin,
    author: RepresentativeId,
    audience: BTreeSet<RepresentativeId>,
    #[serde(default)]
    resolutions: BTreeSet<Pin>,
    #[serde(default)]
    observation: Option<ObservationAttestation>,
}

/// One host-configured case, bound to the case pin in OpenExchange. Serialize
/// only to governed storage. Views recheck the complete publication lineage.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseWorkspace {
    case: Pin,
    graph: DependencyGraph,
    entries: BTreeMap<ObjectId, Vec<CaseEntry>>,
    #[serde(default)]
    definitions: Vec<CaseDefinition>,
    #[serde(default)]
    governance_clock: Option<TimePoint>,
    #[serde(default)]
    positions: Vec<humans::PositionBinding>,
    #[serde(default)]
    decisions: Vec<humans::StoredDecision>,
}

impl std::fmt::Debug for CaseWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaseWorkspace")
            .field("objects", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl CaseWorkspace {
    pub fn new(case: Pin, retained_revisions: usize) -> Self {
        Self {
            case,
            graph: DependencyGraph::new(retained_revisions),
            entries: BTreeMap::new(),
            definitions: Vec::new(),
            governance_clock: None,
            positions: Vec::new(),
            decisions: Vec::new(),
        }
    }

    fn entry(&self, pin: &Pin) -> Result<&CaseEntry, Error> {
        self.entries
            .get(&pin.id)
            .and_then(|v| v.iter().find(|e| e.document.artifact.pin() == pin))
            .ok_or(Error::Denied)
    }

    /// Import only the authenticated author's current, permitted publication.
    /// No caller-supplied typed value bypasses the exact disclosed bytes.
    pub fn import(
        &mut self,
        access: &CaseAccess<'_, '_>,
        session: &ObjectId,
        publication: &Pin,
    ) -> Result<Pin, Error> {
        self.import_checked(access, session, publication, None, None, None)
    }

    /// Admit a successor's exact publication with the authenticated case
    /// owner's approval. The case pin binds the current roster and policy.
    /// Prior revisions and their attribution are never rewritten.
    pub fn import_successor(
        &mut self,
        access: &CaseAccess<'_, '_>,
        session: &ObjectId,
        publication: &Pin,
        owner: &AuthenticatedHuman,
        expected_case: &Pin,
        previous: &Pin,
    ) -> Result<Pin, Error> {
        let d = self.authorize_case(access)?;
        if owner.principal != d.owner || !access.gate.authority.can_issue(&d.owner, &owner.caller) {
            return Err(Error::Denied);
        }
        if &d.header.pin != expected_case {
            return Err(Error::Stale);
        }
        let approval = Handover {
            approved_by: owner.caller.clone(),
            case: expected_case.clone(),
            previous: previous.clone(),
            at: access.gate.now.clone(),
        };
        self.import_checked(access, session, publication, None, None, Some(approval))
    }

    fn import_checked(
        &mut self,
        access: &CaseAccess<'_, '_>,
        session: &ObjectId,
        publication: &Pin,
        verifier: Option<&dyn CaseEvidenceVerifier>,
        observation_verifier: Option<&dyn CaseObservationVerifier>,
        handover: Option<Handover>,
    ) -> Result<Pin, Error> {
        self.case_time(access.gate)?;
        let p = access.exchanges.case_publication(
            access.information,
            access.gate,
            access.caller,
            access.reader,
            session,
            publication,
        )?;
        let latest_case = self
            .definitions
            .last()
            .map(|d| &d.header.pin)
            .unwrap_or(&self.case);
        if p.case.id != self.case.id
            || p.case.version < self.case.version
            || p.case.version > latest_case.version
            || p.object.author != *access.reader
        {
            return Err(Error::Denied);
        }
        if p.object.stale_roster {
            return Err(Error::Stale);
        }
        let document: CaseDocument = decode(p.object.text.as_bytes(), p.object.text.len())?;
        self.check_governance(access, &document.artifact, &p)?;
        if let CaseArtifact::Contribution(contribution) = &document.artifact {
            self.check_contribution(access, contribution, &p)?;
        }
        let pin = document.artifact.pin().clone();
        let operation = match &document.artifact {
            CaseArtifact::Evidence(v) => {
                // Observations, human preferences and authority need dedicated
                // authenticated adapters; agent-authored JSON cannot confer them.
                if matches!(
                    v.kind,
                    EvidenceKind::ExpressedPreference | EvidenceKind::Authority
                ) || (v.kind == EvidenceKind::Observation && observation_verifier.is_none())
                {
                    return Err(Error::Denied);
                }
                ExchangeOperation::Contribute
            }
            CaseArtifact::Interpretation(_) | CaseArtifact::Constraint(_) => {
                ExchangeOperation::Interpret
            }
            CaseArtifact::Alternative(v) => {
                for resource in &v.resources {
                    crate::capacity::valid_window(&resource.window)?;
                    if let Some(q) = &resource.amount {
                        crate::capacity::valid_quantity(q)?;
                    }
                }
                ExchangeOperation::Propose
            }
            CaseArtifact::Recommendation(_) => ExchangeOperation::Propose,
            CaseArtifact::Assessment(_) => ExchangeOperation::Assess,
            CaseArtifact::Resolution(_) => ExchangeOperation::Contribute,
            CaseArtifact::Investigation(_) => ExchangeOperation::RequestInvestigation,
            CaseArtifact::Contribution(v) if v.origin == OriginKind::Correction => {
                ExchangeOperation::Correct
            }
            CaseArtifact::Contribution(_) => ExchangeOperation::Contribute,
            CaseArtifact::Outcome(_) => ExchangeOperation::Contribute,
        };
        if p.object.operation != operation && p.object.operation != ExchangeOperation::Correct {
            return Err(Error::Denied);
        }
        if p.object.operation == ExchangeOperation::Correct
            && !self.entries.contains_key(&pin.id)
            && !matches!(&document.artifact, CaseArtifact::Contribution(c) if c.origin == OriginKind::Correction && c.correction_of.is_some())
        {
            return Err(Error::Denied);
        }
        Self::authorize_semantics(access, &p, &document.artifact)?;
        if let Some(provenance) = document.artifact.provenance() {
            let principals: BTreeSet<_> = p
                .audience
                .iter()
                .map(|r| {
                    access
                        .gate
                        .registry
                        .representative(r)
                        .map(|r| r.principal.clone())
                        .ok_or(Error::Denied)
                })
                .collect::<Result<_, _>>()?;
            if provenance.author != *access.caller
                || provenance.audience.principals != principals
                || provenance.audience.purpose != p.purpose
                || provenance.audience.policy != p.policy
            {
                return Err(Error::Denied);
            }
            if provenance.recorded_at.domain != access.gate.now.domain
                || provenance.recorded_at.value > access.gate.now.value
                || provenance.observed_at.as_ref().is_some_and(|t| {
                    t.domain != access.gate.now.domain || t.value > provenance.recorded_at.value
                })
            {
                return Err(Error::Clock);
            }
            if let Some(expiry) = &provenance.fresh_until {
                if expiry.domain != access.gate.now.domain {
                    return Err(Error::Clock);
                }
                if expiry.value <= access.gate.now.value {
                    return Err(Error::Stale);
                }
            }
        }
        let observation = match &document.artifact {
            CaseArtifact::Evidence(e) if e.kind == EvidenceKind::Observation => Some(
                self.verify_observation(access, e, observation_verifier.ok_or(Error::Denied)?)?,
            ),
            _ if observation_verifier.is_some() => return Err(Error::Invalid),
            _ => None,
        };
        if let CaseArtifact::Outcome(outcome) = &document.artifact {
            self.check_outcome(access, outcome, &p.audience)?;
        }
        let old = self.entries.get(&pin.id).and_then(|v| v.last());
        if let Some(approval) = &handover {
            let expected = Pin {
                id: approval.previous.id.clone(),
                version: approval.previous.version.next()?,
            };
            if expected != pin {
                return Err(Error::Stale);
            }
        }
        if let Some(old) = old {
            if old.publication == *publication
                && old.session == *session
                && old.document == document
                && old.observation == observation
                && old.author == p.object.author
                && handover.as_ref().is_none_or(|h| {
                    old.handover.as_ref().is_some_and(|prior| {
                        prior.approved_by == h.approved_by
                            && prior.case == h.case
                            && prior.previous == h.previous
                    })
                })
            {
                return Ok(pin);
            }
            if let Some(approval) = &handover {
                if old.document.artifact.pin() != &approval.previous {
                    return Err(Error::Stale);
                }
                if old.author == p.object.author {
                    return Err(Error::Invalid);
                }
                match (&old.document.artifact, &document.artifact) {
                    (CaseArtifact::Recommendation(_), CaseArtifact::Recommendation(_)) => {}
                    (CaseArtifact::Assessment(a), CaseArtifact::Assessment(b))
                        if a.principal == b.principal => {}
                    _ => return Err(Error::Denied),
                }
            } else if old.author != p.object.author {
                return Err(Error::Denied);
            }
            if std::mem::discriminant(&old.document.artifact)
                != std::mem::discriminant(&document.artifact)
            {
                return Err(Error::Invalid);
            }
        } else if handover.is_some() {
            return Err(Error::Stale);
        }
        let (mut dependencies, unresolved) = document.artifact.references();
        let resolutions = self.resolution_lineage(access, &document.artifact)?;
        dependencies.extend(resolutions.iter().cloned());
        if let CaseArtifact::Resolution(resolution) = &document.artifact {
            self.verify_resolution(access, resolution, verifier.ok_or(Error::Denied)?)?;
        }
        for relation in &document.relationships {
            if relation.from != pin {
                return Err(Error::Invalid);
            }
            if relation.relation == Relation::Supersedes {
                if relation.to.id != pin.id || relation.to.version >= pin.version {
                    return Err(Error::Invalid);
                }
                self.entry(&relation.to)?;
            } else {
                dependencies.insert(relation.to.clone());
            }
        }
        for dep in &dependencies {
            let view = self.view(access, dep)?;
            if !view.current {
                return Err(Error::Stale);
            }
            if !p.audience.is_subset(&self.entry(dep)?.audience) {
                return Err(Error::Denied);
            }
        }
        // Validate typed roles as well as the generic graph edges.
        match &document.artifact {
            CaseArtifact::Constraint(v)
                if !matches!(
                    self.entry(&v.interpretation)?.document.artifact,
                    CaseArtifact::Interpretation(_)
                ) =>
            {
                return Err(Error::Invalid);
            }
            CaseArtifact::Alternative(v) => {
                for constraint in &v.constraints {
                    if !matches!(
                        self.entry(constraint)?.document.artifact,
                        CaseArtifact::Constraint(_)
                    ) {
                        return Err(Error::Invalid);
                    }
                }
            }
            _ => {}
        }
        let original = match &document.artifact {
            CaseArtifact::Contribution(c) => c.correction_of.as_ref(),
            _ => None,
        };
        self.graph.put_replacing(
            pin.clone(),
            dependencies,
            if matches!(
                document.artifact,
                CaseArtifact::Contribution(_) | CaseArtifact::Outcome(_)
            ) {
                InvalidationMode::ReviewOnly
            } else {
                InvalidationMode::Recompute
            },
            unresolved,
            original,
        )?;
        self.entries
            .entry(pin.id.clone())
            .or_default()
            .push(CaseEntry {
                handover,
                document,
                session: session.clone(),
                publication: publication.clone(),
                author: p.object.author,
                audience: p.audience,
                resolutions,
                observation,
            });
        self.governance_clock = Some(access.gate.now.clone());
        Ok(pin)
    }

    /// Project explicitly selected current alternatives for capacity analysis.
    /// The host must separately project an authorized CapacitySnapshot; this
    /// neither reads a resource store nor authorizes a reservation.
    pub fn capacity_options(
        &self,
        access: &CaseAccess<'_, '_>,
        selected: &[Pin],
    ) -> Result<Vec<OptionDemand>, Error> {
        if selected
            .iter()
            .map(|p| &p.id)
            .collect::<BTreeSet<_>>()
            .len()
            != selected.len()
        {
            return Err(Error::Invalid);
        }
        let mut result = Vec::new();
        for pin in selected {
            let view = self.view(access, pin)?;
            if !view.current {
                return Err(Error::Stale);
            }
            let CaseArtifact::Alternative(option) = view.document.artifact else {
                return Err(Error::Invalid);
            };
            let entry = self.entry(pin)?;
            let publication = access.exchanges.case_publication(
                access.information,
                access.gate,
                access.caller,
                access.reader,
                &entry.session,
                &entry.publication,
            )?;
            access.gate.registry.authorize(
                access.caller,
                access.gate.authority,
                access.gate.now,
                access.reader,
                &AccessRequest {
                    operation: Operation::Read,
                    resources: option
                        .resources
                        .iter()
                        .map(|r| r.resource.clone())
                        .collect(),
                    recipients: BTreeSet::new(),
                    purpose: publication.purpose,
                    amounts: BTreeMap::new(),
                },
            )?;
            let principal = access
                .gate
                .registry
                .representative(&view.author)
                .ok_or(Error::Denied)?
                .principal
                .clone();
            result.push(OptionDemand {
                option: CaseOptionRef {
                    case: self.case.clone(),
                    option: pin.clone(),
                },
                principal,
                resources: option.resources,
            });
        }
        Ok(result)
    }

    pub fn view(&self, access: &CaseAccess<'_, '_>, pin: &Pin) -> Result<CaseArtifactView, Error> {
        if self.definitions.is_empty() {
            self.case_time(access.gate)?;
        } else {
            self.authorize_case(access)?;
        }
        let entry = self.entry(pin)?;
        let mut current = self.graph.current(pin);
        for dep in self.graph.closure(&BTreeSet::from([pin.clone()]))? {
            let node = self.entry(&dep)?;
            if let CaseArtifact::Outcome(outcome) = &node.document.artifact {
                self.outcome_history(access, outcome)?;
            }
            if let Some(observation) = &node.observation {
                current &= access
                    .verification
                    .is_some_and(|v| v.current(&observation.verifier));
            }
            current &= self.governance_current(&node.document.artifact);
            if let CaseArtifact::Resolution(resolution) = &node.document.artifact {
                // The issue's historical version identifies the exact criterion;
                // it is not a live dependency back to the revised assessment.
                self.view(access, &resolution.target.record)?;
                current &= access
                    .verification
                    .is_some_and(|a| a.current(&resolution.verifier));
            }
            let p = access.exchanges.case_publication(
                access.information,
                access.gate,
                access.caller,
                access.reader,
                &node.session,
                &node.publication,
            )?;
            Self::authorize_semantics(access, &p, &node.document.artifact)?;
            current &= !p.object.stale_roster && self.graph.current(&dep);
            if let Some(expiry) = node
                .document
                .artifact
                .provenance()
                .and_then(|p| p.fresh_until.as_ref())
            {
                if expiry.domain != access.gate.now.domain {
                    return Err(Error::Clock);
                }
                current &= access.gate.now.value < expiry.value;
            }
        }
        Ok(CaseArtifactView {
            document: entry.document.clone(),
            author: entry.author.clone(),
            current,
            unresolved: self.graph.unresolved(pin)?,
            resolutions: entry.resolutions.clone(),
        })
    }

    fn authorize_semantics(
        access: &CaseAccess<'_, '_>,
        publication: &crate::protocol::CasePublication,
        artifact: &CaseArtifact,
    ) -> Result<(), Error> {
        let author = access
            .gate
            .registry
            .representative(&publication.object.author)
            .ok_or(Error::Denied)?;
        let recipients = publication
            .audience
            .iter()
            .filter(|r| *r != &author.id)
            .map(|r| {
                access
                    .gate
                    .registry
                    .representative(r)
                    .map(|r| r.principal.clone())
                    .ok_or(Error::Denied)
            })
            .collect::<Result<_, _>>()?;
        let operation = match artifact {
            CaseArtifact::Evidence(_) => Operation::Contribute,
            CaseArtifact::Interpretation(_) | CaseArtifact::Constraint(_) => Operation::Interpret,
            CaseArtifact::Alternative(_) | CaseArtifact::Recommendation(_) => Operation::Propose,
            CaseArtifact::Assessment(_) => Operation::Assess,
            CaseArtifact::Resolution(_) => Operation::Investigate,
            CaseArtifact::Investigation(_) => Operation::Investigate,
            CaseArtifact::Contribution(v) if v.origin == OriginKind::Correction => {
                Operation::Correct
            }
            CaseArtifact::Contribution(_) => Operation::Contribute,
            CaseArtifact::Outcome(_) => Operation::Contribute,
        };
        access.gate.registry.authorize(
            &author.actor,
            access.gate.authority,
            access.gate.now,
            &author.id,
            &AccessRequest {
                operation,
                resources: BTreeSet::from([publication.resource.clone()]),
                recipients,
                purpose: publication.purpose.clone(),
                amounts: BTreeMap::new(),
            },
        )?;
        Ok(())
    }
}
