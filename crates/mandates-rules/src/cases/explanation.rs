use super::*;

impl CaseWorkspace {
    pub(super) fn check_contribution(
        &self,
        access: &CaseAccess<'_, '_>,
        c: &Contribution,
        publication: &crate::protocol::CasePublication,
    ) -> Result<(), Error> {
        if c.pin.version != Version(1) || c.private_source.is_some() || c.content.trim().is_empty()
        {
            return Err(Error::Invalid);
        }
        if let Some(old) = self.entries.get(&c.pin.id).and_then(|v| v.last()) {
            return if old.document.artifact == CaseArtifact::Contribution(c.clone()) {
                Ok(())
            } else {
                Err(Error::Denied)
            };
        }
        let principals = publication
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
            .collect::<Result<BTreeSet<_>, _>>()?;
        if c.audience.principals != principals
            || c.audience.purpose != publication.purpose
            || c.audience.policy != publication.policy
        {
            return Err(Error::Denied);
        }
        if matches!(c.origin, OriginKind::Synthesis | OriginKind::Validation)
            && c.lineage.is_empty()
        {
            return Err(Error::Invalid);
        }
        if (c.origin == OriginKind::Correction) != c.correction_of.is_some() {
            return Err(Error::Invalid);
        }
        if let Some(original) = &c.correction_of {
            let old = self.entry(original)?;
            if !matches!(old.document.artifact, CaseArtifact::Contribution(_))
                || old.author != *access.reader
                || !publication.audience.is_subset(&old.audience)
            {
                return Err(Error::Denied);
            }
            if !self.view(access, original)?.current {
                return Err(Error::Stale);
            }
        }
        let human_origin = matches!(c.origin, OriginKind::HumanIdea | OriginKind::HumanFraming);
        let compatible_human_sources: BTreeSet<_> = publication
            .credit
            .human_origins
            .iter()
            .filter(|(_, kind)| match c.origin {
                OriginKind::HumanIdea => *kind == HumanInteractionKind::Idea,
                OriginKind::HumanFraming => matches!(
                    kind,
                    HumanInteractionKind::Idea
                        | HumanInteractionKind::Question
                        | HumanInteractionKind::Exploration
                ),
                OriginKind::Correction => *kind == HumanInteractionKind::Correction,
                _ => true,
            })
            .map(|(human, _)| human.clone())
            .collect();
        if human_origin
            && (!publication.credit.reviewed
                || compatible_human_sources.is_empty()
                || c.attribution != publication.credit.attribution)
        {
            return Err(Error::Denied);
        }
        let mut historical = c.correction_of.as_ref();
        let mut visited = BTreeSet::new();
        while let Some(original) = historical {
            if !visited.insert(original) || visited.len() > self.graph.capacity() {
                return Err(Error::Invalid);
            }
            let CaseArtifact::Contribution(old) = &self.entry(original)?.document.artifact else {
                return Err(Error::Invalid);
            };
            if matches!(old.origin, OriginKind::HumanIdea | OriginKind::HumanFraming)
                && (!publication.credit.reviewed
                    || compatible_human_sources.is_empty()
                    || c.attribution != publication.credit.attribution)
            {
                return Err(Error::Denied);
            }
            historical = old.correction_of.as_ref();
        }
        let mut known = BTreeSet::new();
        for reference in self.graph.closure(&c.lineage.iter().cloned().collect())? {
            if let CaseArtifact::Contribution(parent) = &self.entry(&reference)?.document.artifact {
                match &parent.attribution {
                    Attribution::Known(names) | Attribution::Joint(names) => {
                        known.extend(names.iter().cloned())
                    }
                    _ => {}
                }
            }
        }
        if !human_origin {
            known.insert(access.caller.clone());
        }
        if publication.credit.reviewed && c.attribution == publication.credit.attribution {
            known.extend(compatible_human_sources);
        }
        match &c.attribution {
            Attribution::Known(names) | Attribution::Joint(names)
                if names.is_empty() || !names.is_subset(&known) =>
            {
                return Err(Error::Denied);
            }
            Attribution::Disputed(pins) => {
                if pins.is_empty() {
                    return Err(Error::Invalid);
                }
                for pin in pins {
                    if !matches!(
                        self.entry(pin)?.document.artifact,
                        CaseArtifact::Contribution(_)
                    ) {
                        return Err(Error::Invalid);
                    }
                }
            }
            _ => {}
        }
        if c.origin == OriginKind::AgentSuggestion
            && !(c.attribution == Attribution::Unknown
                || matches!(&c.attribution, Attribution::Known(names) if *names == BTreeSet::from([access.caller.clone()])))
        {
            // An owner is not the author of an agent suggestion.
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Groups known public lineage for display, never as a vote or evidence weight.
    /// Each contributor keeps their own credit; a synthesis does not absorb it.
    pub fn contribution_families(
        &self,
        access: &CaseAccess<'_, '_>,
        seeds: &[Pin],
    ) -> Result<Vec<ContributionFamily>, Error> {
        let mut grouped: BTreeMap<BTreeSet<Pin>, Vec<Contribution>> = BTreeMap::new();
        for pin in seeds {
            if !matches!(
                self.entry(pin)?.document.artifact,
                CaseArtifact::Contribution(_)
            ) {
                return Err(Error::Invalid);
            }
        }
        let mut pending = seeds.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(pin) = pending.pop() {
            if !seen.insert(pin.clone()) {
                continue;
            }
            if seen.len() > self.graph.capacity() {
                return Err(Error::Limit);
            }
            let view = self.view(access, &pin)?;
            pending.extend(self.entry(&pin)?.document.artifact.references().0);
            let CaseArtifact::Contribution(c) = view.document.artifact else {
                continue;
            };
            let roots = self.contribution_roots(access, &c.pin)?;
            pending.extend(c.correction_of.iter().cloned());
            grouped.entry(roots).or_default().push(c);
        }
        Ok(grouped
            .into_iter()
            .map(|(roots, mut contributions)| {
                contributions.sort_by(|a, b| a.pin.cmp(&b.pin));
                ContributionFamily {
                    roots,
                    contributions,
                }
            })
            .collect())
    }

    fn contribution_roots(
        &self,
        access: &CaseAccess<'_, '_>,
        seed: &Pin,
    ) -> Result<BTreeSet<Pin>, Error> {
        let mut roots = BTreeSet::new();
        let mut pending = vec![seed.clone()];
        let mut seen = BTreeSet::new();
        while let Some(pin) = pending.pop() {
            if !seen.insert(pin.clone()) {
                continue;
            }
            if seen.len() > self.graph.capacity() {
                return Err(Error::Limit);
            }
            let view = self.view(access, &pin)?;
            let mut parents = self.entry(&pin)?.document.artifact.references().0;
            if let CaseArtifact::Contribution(c) = view.document.artifact {
                parents.extend(c.correction_of);
            }
            if parents.is_empty() {
                roots.insert(pin);
            } else {
                pending.extend(parents);
            }
        }
        Ok(roots)
    }

    pub fn brief(
        &self,
        access: &CaseAccess<'_, '_>,
        recommendation: &Pin,
    ) -> Result<AuthorizedBrief, Error> {
        let header = self.authorize_case(access)?.header.clone();
        let rec = self.view(access, recommendation)?;
        let CaseArtifact::Recommendation(recommendation) = rec.document.artifact else {
            return Err(Error::Invalid);
        };
        let consensus = self.consensus(access, &recommendation.pin)?;
        let current = rec.current && consensus.status != ConsensusStatus::Stale;
        let mut brief = AuthorizedBrief {
            case: header.pin,
            question: header.question,
            objectives: header.objectives,
            recommendation,
            alternatives: vec![],
            evidence: vec![],
            resolutions: vec![],
            constraints: vec![],
            interpretations: vec![],
            assessments: vec![],
            contributions: vec![],
            outcomes: vec![],
            consensus,
            unresolved: rec.unresolved,
            current,
        };
        let mut contributions = Vec::new();
        for pin in self
            .graph
            .closure(&BTreeSet::from([brief.recommendation.pin.clone()]))?
        {
            match self.view(access, &pin)?.document.artifact {
                CaseArtifact::Alternative(v) => brief.alternatives.push(v),
                CaseArtifact::Evidence(v) => brief.evidence.push(v),
                CaseArtifact::Resolution(v) => brief.resolutions.push(v),
                CaseArtifact::Constraint(v) => brief.constraints.push(v),
                CaseArtifact::Interpretation(v) => brief.interpretations.push(v),
                CaseArtifact::Contribution(v) => contributions.push(v.pin),
                CaseArtifact::Outcome(v) => brief.outcomes.push(self.outcome(access, &v.pin)?),
                _ => {}
            }
        }
        for pin in &brief.consensus.assessments {
            if let CaseArtifact::Assessment(a) = self.view(access, pin)?.document.artifact {
                brief.assessments.push(a);
            }
        }
        brief
            .unresolved
            .extend(brief.consensus.unresolved.iter().cloned());
        brief.contributions = self.contribution_families(access, &contributions)?;
        Ok(brief)
    }

    pub fn explain(
        &self,
        access: &CaseAccess<'_, '_>,
        recommendation: &Pin,
        request: ExplanationRequest,
    ) -> Result<PersonalExplanation, Error> {
        if checked_count([request.explore.len(), request.terms.len()])? > self.graph.capacity() {
            return Err(Error::Limit);
        }
        let core = self.brief(access, recommendation)?;
        let principal = access
            .gate
            .registry
            .representative(access.reader)
            .ok_or(Error::Denied)?
            .principal
            .clone();
        let mut glossary: BTreeMap<String, Vec<Gloss>> = BTreeMap::new();
        for interpretation in &core.interpretations {
            for (term, meaning) in &interpretation.vocabulary {
                if request.terms.is_empty() || request.terms.contains(term) {
                    glossary.entry(term.clone()).or_default().push(Gloss {
                        interpretation: interpretation.pin.clone(),
                        meaning: meaning.clone(),
                    });
                }
            }
        }
        let detail = if request.depth == ExplanationDepth::Detailed {
            self.graph
                .closure(&BTreeSet::from([recommendation.clone()]))?
                .iter()
                .map(|p| self.view(access, p))
                .collect::<Result<_, _>>()?
        } else {
            vec![]
        };
        let explored = request
            .explore
            .iter()
            .map(|p| self.view(access, p))
            .collect::<Result<_, _>>()?;
        Ok(PersonalExplanation {
            principal,
            core,
            glossary,
            detail,
            explored,
        })
    }
}
