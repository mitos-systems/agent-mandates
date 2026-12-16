use super::*;

/// Current verifier versions come from the host, never from wire credentials.
#[derive(Clone, Debug)]
pub struct VerificationAuthority {
    pub fresh: bool,
    pub verifiers: BTreeMap<ObjectId, Version>,
}

impl VerificationAuthority {
    pub fn current(&self, verifier: &Pin) -> bool {
        self.fresh && self.verifiers.get(&verifier.id) == Some(&verifier.version)
    }
}

/// Issue, criterion and visible evidence submitted for host evaluation.
pub struct ResolutionInput {
    pub case: DecisionCase,
    pub proposal: CaseResolution,
    pub subject: CaseArtifactView,
    pub criterion: String,
    pub evidence: Vec<CaseArtifactView>,
}

/// Application-owned deterministic evidence rules. The host selects and versions
/// this adapter; do not implement it as acceptance of an agent's asserted verdict.
/// It has only authorized projections and cannot mutate case state or dispatch.
pub trait CaseEvidenceVerifier {
    fn policy(&self) -> Pin;
    fn evaluate(&self, input: &ResolutionInput) -> ResolutionFinding;
}

impl CaseWorkspace {
    pub fn import_evaluated(
        &mut self,
        access: &CaseAccess<'_, '_>,
        session: &ObjectId,
        publication: &Pin,
        verifier: &dyn CaseEvidenceVerifier,
    ) -> Result<Pin, Error> {
        self.import_checked(access, session, publication, Some(verifier), None, None)
    }

    pub(super) fn verify_resolution(
        &self,
        access: &CaseAccess<'_, '_>,
        resolution: &CaseResolution,
        verifier: &dyn CaseEvidenceVerifier,
    ) -> Result<(), Error> {
        if verifier.policy() != resolution.verifier
            || !access
                .verification
                .is_some_and(|v| v.current(&resolution.verifier))
        {
            return Err(Error::Denied);
        }
        if resolution.evidence.is_empty()
            || resolution.explanation.trim().is_empty()
            || resolution.evidence.iter().collect::<BTreeSet<_>>().len()
                != resolution.evidence.len()
        {
            return Err(Error::Invalid);
        }
        if matches!(self.entries.get(&resolution.pin.id).and_then(|v| v.last()).map(|entry| &entry.document.artifact),
            Some(CaseArtifact::Resolution(old)) if old.target != resolution.target)
        {
            return Err(Error::Invalid);
        }
        let subject = self.view(access, &resolution.target.record)?;
        let criterion = match &resolution.target.issue {
            ResolutionIssue::Condition(id) => governance::conditions(&subject.document.artifact)
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.resolution_criteria.clone())
                .ok_or(Error::Denied)?,
            ResolutionIssue::Question(question) => {
                let CaseArtifact::Recommendation(rec) = &subject.document.artifact else {
                    return Err(Error::Invalid);
                };
                if !rec.unresolved.contains(question) {
                    return Err(Error::Denied);
                }
                question.clone()
            }
        };
        let mut evidence = Vec::new();
        for pin in &resolution.evidence {
            let view = self.view(access, pin)?;
            if !view.current {
                return Err(Error::Stale);
            }
            if !matches!(view.document.artifact, CaseArtifact::Evidence(_)) {
                return Err(Error::Invalid);
            }
            // Hypotheses, inferred preferences and inconclusive evidence cannot
            // become a conclusive proof merely because an adapter says so.
            if resolution.finding == ResolutionFinding::Satisfied && !view.unresolved.is_empty() {
                return Err(Error::Invalid);
            }
            evidence.push(view);
        }
        let input = ResolutionInput {
            case: self.authorize_case(access)?.header.clone(),
            proposal: resolution.clone(),
            subject,
            criterion,
            evidence,
        };
        if verifier.evaluate(&input) != resolution.finding {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Preserve discharged obligations across every later revision. A fresh
    /// matching proof may replace an old proof after evidence/verifier changes;
    /// omitting the dependency cannot manufacture independence.
    pub(super) fn resolution_lineage(
        &self,
        access: &CaseAccess<'_, '_>,
        artifact: &CaseArtifact,
    ) -> Result<BTreeSet<Pin>, Error> {
        let Some(old) = self.entries.get(&artifact.pin().id).and_then(|v| v.last()) else {
            return Ok(BTreeSet::new());
        };
        let supplied = artifact.references().0;
        let mut required = Vec::new();
        for pin in &old.resolutions {
            let CaseArtifact::Resolution(resolution) = &self.entry(pin)?.document.artifact else {
                return Err(Error::Invalid);
            };
            required.push((resolution.target.clone(), Some(pin.clone())));
        }
        for condition in governance::conditions(&old.document.artifact) {
            if !governance::conditions(artifact).iter().any(|c| {
                c.id == condition.id && c.resolution_criteria == condition.resolution_criteria
            }) {
                required.push((
                    ResolutionTarget {
                        record: old.document.artifact.pin().clone(),
                        issue: ResolutionIssue::Condition(condition.id.clone()),
                    },
                    None,
                ));
            }
        }
        if let (CaseArtifact::Recommendation(previous), CaseArtifact::Recommendation(next)) =
            (&old.document.artifact, artifact)
        {
            for question in &previous.unresolved {
                if !next.unresolved.contains(question) {
                    required.push((
                        ResolutionTarget {
                            record: previous.pin.clone(),
                            issue: ResolutionIssue::Question(question.clone()),
                        },
                        None,
                    ));
                }
            }
        }
        let mut result = BTreeSet::new();
        for (target, inherited) in required {
            let candidates = supplied.iter().chain(inherited.iter());
            let mut accepted = None;
            for pin in candidates {
                let Ok(entry) = self.entry(pin) else {
                    continue;
                };
                let CaseArtifact::Resolution(resolution) = &entry.document.artifact else {
                    continue;
                };
                if resolution.target != target || resolution.finding != ResolutionFinding::Satisfied
                {
                    continue;
                }
                if self
                    .view(access, pin)
                    .is_ok_and(|v| v.current && v.unresolved.is_empty())
                {
                    accepted = Some(pin.clone());
                    break;
                }
            }
            result.insert(accepted.ok_or(Error::Denied)?);
        }
        Ok(result)
    }
}
