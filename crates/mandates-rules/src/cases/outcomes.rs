//! Verified observations and retrospective comparison. A review never amends a
//! made decision, certifies its conclusions, reserves resources or dispatches.
use super::*;

/// Case and evidence presented to the host observation verifier.
pub struct ObservationInput {
    pub case: DecisionCase,
    pub evidence: Evidence,
}
/// Trusted source adapter, selected by the host. It must bind the exact evidence
/// and observation time to independently held source receipts, not accept a model
/// claiming it observed something. A verifier-version change stales old findings.
pub trait CaseObservationVerifier {
    fn policy(&self) -> Pin;
    fn attest(&self, input: &ObservationInput) -> Option<Pin>;
}
impl CaseWorkspace {
    pub fn import_observed(
        &mut self,
        access: &CaseAccess<'_, '_>,
        session: &ObjectId,
        publication: &Pin,
        verifier: &dyn CaseObservationVerifier,
    ) -> Result<Pin, Error> {
        self.import_checked(access, session, publication, None, Some(verifier), None)
    }
    pub(super) fn verify_observation(
        &self,
        access: &CaseAccess<'_, '_>,
        evidence: &Evidence,
        verifier: &dyn CaseObservationVerifier,
    ) -> Result<ObservationAttestation, Error> {
        let policy = verifier.policy();
        if !access.verification.is_some_and(|v| v.current(&policy))
            || evidence.kind != EvidenceKind::Observation
            || evidence.provenance.observed_at.is_none()
        {
            return Err(Error::Denied);
        }
        let receipt = verifier
            .attest(&ObservationInput {
                case: self.authorize_case(access)?.header.clone(),
                evidence: evidence.clone(),
            })
            .ok_or(Error::Denied)?;
        if receipt.id.0.is_empty() || receipt.id.0.len() > 4096 || receipt.version.0 == 0 {
            return Err(Error::Invalid);
        }
        Ok(ObservationAttestation {
            verifier: policy,
            receipt,
        })
    }
    pub(super) fn outcome_history(
        &self,
        access: &CaseAccess<'_, '_>,
        review: &OutcomeReview,
    ) -> Result<(DecisionRecord, Vec<Alternative>), Error> {
        self.authorize_case(access)?;
        let stored = self
            .decisions
            .iter()
            .find(|d| d.record.pin == review.decision)
            .ok_or(Error::Denied)?;
        if !stored.audience.contains(access.reader) || review.predicted != stored.record.selected {
            return Err(Error::Denied);
        }
        let mut predicted = vec![];
        for pin in &review.predicted {
            let view = self.view(access, pin)?;
            let CaseArtifact::Alternative(alternative) = view.document.artifact else {
                return Err(Error::Invalid);
            };
            predicted.push(alternative);
        }
        // These reads check permission to the old rationale's dependencies. They
        // may be stale: historical decisions remain reviewable after corrections.
        for pin in &stored.record.material_evidence {
            self.view(access, pin)?;
        }
        for pin in &stored.record.dissent {
            self.view(access, pin)?;
        }
        self.view(access, &stored.record.recommendation)?;
        Ok((stored.record.clone(), predicted))
    }
    pub(super) fn check_outcome(
        &self,
        access: &CaseAccess<'_, '_>,
        review: &OutcomeReview,
        audience: &BTreeSet<RepresentativeId>,
    ) -> Result<(), Error> {
        let definition = self.authorize_case(access)?;
        let (decision, _) = self.outcome_history(access, review)?;
        if review.provenance.recorded_at.value < decision.at.value {
            return Err(Error::Clock);
        }
        let stored = self
            .decisions
            .iter()
            .find(|d| d.record.pin == decision.pin)
            .ok_or(Error::Denied)?;
        let participants: BTreeSet<_> = definition
            .header
            .participants
            .iter()
            .flat_map(|p| p.representatives.iter().cloned())
            .collect();
        if !participants.is_subset(audience) || !audience.is_subset(&stored.audience) {
            return Err(Error::Denied);
        }
        if review.pin.version != Version(1)
            || review.observed.is_empty()
            || review.conclusions.trim().is_empty()
            || review.observed.iter().collect::<BTreeSet<_>>().len() != review.observed.len()
            || review.observed.iter().any(|p| review.predicted.contains(p))
        {
            return Err(Error::Invalid);
        }
        for pin in &review.observed {
            let view = self.view(access, pin)?;
            let CaseArtifact::Evidence(evidence) = view.document.artifact else {
                return Err(Error::Invalid);
            };
            if !view.current {
                return Err(Error::Stale);
            }
            if evidence.kind != EvidenceKind::Observation || self.entry(pin)?.observation.is_none()
            {
                return Err(Error::Denied);
            }
            let observed = evidence
                .provenance
                .observed_at
                .as_ref()
                .ok_or(Error::Denied)?;
            if observed.domain != decision.at.domain
                || observed.value < decision.at.value
                || observed.value > review.provenance.recorded_at.value
                || evidence.provenance.recorded_at.value > review.provenance.recorded_at.value
            {
                return Err(Error::Clock);
            }
        }
        Ok(())
    }
    /// Returns governed historical predictions and current observed findings
    /// separately. Conclusions remain attributed interpretation, never proof of
    /// causality or permission to continue executing the original decision.
    pub fn outcome(&self, access: &CaseAccess<'_, '_>, pin: &Pin) -> Result<OutcomeView, Error> {
        let view = self.view(access, pin)?;
        let CaseArtifact::Outcome(record) = view.document.artifact else {
            return Err(Error::Invalid);
        };
        let (decision, predicted) = self.outcome_history(access, &record)?;
        let mut observed = vec![];
        let mut attestations = vec![];
        for pin in &record.observed {
            let CaseArtifact::Evidence(evidence) = self.view(access, pin)?.document.artifact else {
                return Err(Error::Invalid);
            };
            observed.push(evidence);
            attestations.push(ObservationReceipt {
                evidence: pin.clone(),
                attestation: self.entry(pin)?.observation.clone().ok_or(Error::Denied)?,
            });
        }
        Ok(OutcomeView {
            record,
            decision,
            predicted,
            observed,
            attestations,
            current: view.current,
            unresolved: view.unresolved,
        })
    }
}
