use super::*;

struct FixtureVerifier;
impl CaseEvidenceVerifier for FixtureVerifier {
    fn policy(&self) -> Pin {
        pin("fixture-customer-receipts", 1)
    }
    fn evaluate(&self, input: &ResolutionInput) -> ResolutionFinding {
        if input.criterion != "Customer confirms scope" {
            return ResolutionFinding::Refuted;
        }
        // Synthetic receipt vocabulary, not a production natural-language verifier.
        match &input.evidence[0].document.artifact {
            CaseArtifact::Evidence(e)
                if e.claim == "Fixture receipt 42: customer confirmed scope" =>
            {
                ResolutionFinding::Satisfied
            }
            CaseArtifact::Evidence(e)
                if e.claim == "Fixture receipt 43: interview inconclusive" =>
            {
                ResolutionFinding::Inconclusive
            }
            _ => ResolutionFinding::Refuted,
        }
    }
}
fn verification() -> VerificationAuthority {
    VerificationAuthority {
        fresh: true,
        verifiers: BTreeMap::from([("fixture-customer-receipts".into(), Version(1))]),
    }
}
fn receipt(version: u64, text: &str) -> CaseDocument {
    let mut doc = evidence("customer-receipt", version);
    if let CaseArtifact::Evidence(e) = &mut doc.artifact {
        e.claim = text.into();
        e.uncertainty = None;
        e.provenance.audience.principals =
            ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
    }
    doc
}
fn resolution(target: ResolutionTarget, finding: ResolutionFinding) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Resolution(CaseResolution {
            pin: pin("resolution", 1),
            case: pin("case", 1),
            target,
            evidence: vec![pin("customer-receipt", 1)],
            verifier: FixtureVerifier.policy(),
            finding,
            explanation: "Verified the synthetic customer receipt for this exact criterion".into(),
        }),
        relationships: vec![],
    }
}
fn condition_target() -> ResolutionTarget {
    ResolutionTarget {
        record: pin("assessment-d", 1),
        issue: ResolutionIssue::Condition("customer-check".into()),
    }
}
impl Fixture {
    fn verified_access<T>(
        &self,
        reader: &str,
        authority: &VerificationAuthority,
        action: impl FnOnce(CaseAccess<'_, '_>) -> T,
    ) -> T {
        action(CaseAccess {
            verification: Some(authority),
            exchanges: &self.book,
            information: &self.info,
            gate: &InformationGate {
                registry: &self.registry,
                authority: &self.auth,
                now: &self.now,
            },
            caller: &actor(reader),
            reader: &reader.into(),
        })
    }
    fn resolution_publication(&mut self, doc: &CaseDocument, key: &str) -> Pin {
        self.source(key, 1, serde_json::to_string(doc).unwrap());
        self.apply(
            "a",
            key,
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["b", "c", "d"],
                key,
                vec![],
            ),
        )
        .unwrap()
        .object
        .unwrap()
    }
    fn evaluate_resolution(
        &self,
        cases: &mut CaseWorkspace,
        p: &Pin,
        authority: &VerificationAuthority,
    ) -> Result<Pin, Error> {
        self.verified_access("a", authority, |a| {
            cases.import_evaluated(&a, &"session".into(), p, &FixtureVerifier)
        })
    }
    fn publish_verified_assessment(
        &mut self,
        cases: &mut CaseWorkspace,
        version: u64,
        deps: Vec<Pin>,
    ) -> Result<Pin, Error> {
        let mut doc = assessment("d", version, 1, AssessmentStatus::Support);
        if let CaseArtifact::Assessment(a) = &mut doc.artifact {
            a.dependencies = deps;
        }
        let key = format!("reassessment-{version}");
        self.source(&key, 1, serde_json::to_string(&doc).unwrap());
        let p = self
            .apply(
                "d",
                &key,
                publish(
                    Version(1),
                    None,
                    ExchangeOperation::Assess,
                    &["a", "b", "c"],
                    &key,
                    vec![],
                ),
            )
            .unwrap()
            .object
            .unwrap();
        self.verified_access("d", &verification(), |a| {
            cases.import(&a, &"session".into(), &p)
        })
    }
    fn verified_consensus(
        &self,
        cases: &CaseWorkspace,
        authority: &VerificationAuthority,
    ) -> ConsensusReport {
        self.verified_access("a", authority, |a| {
            cases.consensus(&a, &pin("recommendation", 1))
        })
        .unwrap()
    }
}
fn conditional_setup() -> (Fixture, CaseWorkspace) {
    let (mut f, mut cases) = setup();
    for id in ["a", "b", "c"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("support-{id}"),
            &assessment(id, 1, 1, AssessmentStatus::Support),
        )
        .unwrap();
    }
    let mut conditional = assessment("d", 1, 1, AssessmentStatus::ConditionalSupport);
    if let CaseArtifact::Assessment(a) = &mut conditional.artifact {
        a.conditions.push(Condition {
            id: "customer-check".into(),
            dependencies: vec![],
            resolution_criteria: "Customer confirms scope".into(),
        });
    }
    f.publish_governed(&mut cases, "d", "conditional", &conditional)
        .unwrap();
    (f, cases)
}

#[test]
fn conclusive_evidence_needs_explicit_reassessment_and_lineage_survives_later_revisions() {
    let (mut f, mut cases) = conditional_setup();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt",
        &receipt(1, "Fixture receipt 42: customer confirmed scope"),
    )
    .unwrap();
    let p = f.resolution_publication(
        &resolution(condition_target(), ResolutionFinding::Satisfied),
        "resolution",
    );
    let before = cases.clone();
    assert_eq!(f.import_case(&mut cases, &p), Err(Error::Denied));
    assert_eq!(cases, before);
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::ConditionalConsensus
    );
    f.publish_verified_assessment(&mut cases, 2, vec![pin("resolution", 1)])
        .unwrap();
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::QualifiedConsensus
    );
    // Omission in a later publication cannot discard the checked proof lineage.
    f.publish_verified_assessment(&mut cases, 3, vec![])
        .unwrap();
    let v = f
        .verified_access("b", &verification(), |a| {
            cases.view(&a, &pin("assessment-d", 3))
        })
        .unwrap();
    assert_eq!(v.resolutions, BTreeSet::from([pin("resolution", 1)]));
    let mut restored: CaseWorkspace =
        serde_json::from_str(&serde_json::to_string(&cases).unwrap()).unwrap();
    assert_eq!(restored, cases);
    f.publish_governed(
        &mut restored,
        "a",
        "correction",
        &receipt(
            2,
            "Fixture receipt 44: customer withdrew scope confirmation",
        ),
    )
    .unwrap();
    assert_eq!(
        f.verified_consensus(&restored, &verification()).status,
        ConsensusStatus::Incomplete
    );
    assert_eq!(
        f.publish_verified_assessment(&mut restored, 4, vec![]),
        Err(Error::Denied)
    );
}

#[test]
fn verifier_version_and_freshness_are_checked_again_at_consensus() {
    let (mut f, mut cases) = conditional_setup();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt",
        &receipt(1, "Fixture receipt 42: customer confirmed scope"),
    )
    .unwrap();
    let p = f.resolution_publication(
        &resolution(condition_target(), ResolutionFinding::Satisfied),
        "resolution",
    );
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    f.publish_verified_assessment(&mut cases, 2, vec![pin("resolution", 1)])
        .unwrap();
    let mut revoked = verification();
    revoked.fresh = false;
    assert_eq!(
        f.verified_consensus(&cases, &revoked).status,
        ConsensusStatus::Incomplete
    );
    let mut changed = verification();
    changed
        .verifiers
        .insert("fixture-customer-receipts".into(), Version(2));
    assert_eq!(
        f.verified_consensus(&cases, &changed).status,
        ConsensusStatus::Incomplete
    );
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Incomplete);
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::QualifiedConsensus
    );
}

#[test]
fn inconclusive_research_and_forged_verdicts_do_not_discharge_conditions() {
    let (mut f, mut cases) = conditional_setup();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt",
        &receipt(1, "Fixture receipt 43: interview inconclusive"),
    )
    .unwrap();
    let p = f.resolution_publication(
        &resolution(condition_target(), ResolutionFinding::Satisfied),
        "forged",
    );
    let before = cases.clone();
    assert_eq!(
        f.evaluate_resolution(&mut cases, &p, &verification()),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
    let p = f.resolution_publication(
        &resolution(condition_target(), ResolutionFinding::Inconclusive),
        "inconclusive",
    );
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    assert_eq!(
        f.publish_verified_assessment(&mut cases, 2, vec![pin("resolution", 1)]),
        Err(Error::Denied)
    );
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::ConditionalConsensus
    );
}

#[test]
fn a_hypothesis_cannot_certify_a_customer_requirement_even_with_a_matching_phrase() {
    let (mut f, mut cases) = conditional_setup();
    let mut hypothetical = receipt(1, "Fixture receipt 42: customer confirmed scope");
    if let CaseArtifact::Evidence(e) = &mut hypothetical.artifact {
        e.kind = EvidenceKind::Hypothesis;
    }
    f.publish_governed(&mut cases, "a", "hypothesis", &hypothetical)
        .unwrap();
    let p = f.resolution_publication(
        &resolution(condition_target(), ResolutionFinding::Satisfied),
        "resolution",
    );
    assert_eq!(
        f.evaluate_resolution(&mut cases, &p, &verification()),
        Err(Error::Invalid)
    );
}

#[test]
fn refreshed_evidence_and_exact_replacement_proof_can_restore_support() {
    let (mut f, mut cases) = conditional_setup();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt",
        &receipt(1, "Fixture receipt 42: customer confirmed scope"),
    )
    .unwrap();
    let mut doc = resolution(condition_target(), ResolutionFinding::Satisfied);
    let p = f.resolution_publication(&doc, "resolution");
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    f.publish_verified_assessment(&mut cases, 2, vec![pin("resolution", 1)])
        .unwrap();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt-v2",
        &receipt(2, "Fixture receipt 42: customer confirmed scope"),
    )
    .unwrap();
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::Incomplete
    );
    if let CaseArtifact::Resolution(r) = &mut doc.artifact {
        r.pin.version = Version(2);
        r.evidence = vec![pin("customer-receipt", 2)];
    }
    let p = f.resolution_publication(&doc, "resolution-v2");
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    // Refreshing the proof still does not refresh the principal's old support.
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::Incomplete
    );
    f.publish_verified_assessment(&mut cases, 3, vec![pin("resolution", 2)])
        .unwrap();
    assert_eq!(
        f.verified_consensus(&cases, &verification()).status,
        ConsensusStatus::QualifiedConsensus
    );
    let v = f
        .verified_access("a", &verification(), |a| {
            cases.view(&a, &pin("assessment-d", 3))
        })
        .unwrap();
    assert_eq!(v.resolutions, BTreeSet::from([pin("resolution", 2)]));
}

#[test]
fn resolving_a_recommendation_question_requires_exact_proof_and_new_assessments() {
    let (mut f, mut cases) = setup();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.unresolved.push("Customer confirms scope".into());
    }
    f.publish_governed(&mut cases, "a", "uncertain", &rec)
        .unwrap();
    f.publish_governed(
        &mut cases,
        "a",
        "receipt",
        &receipt(1, "Fixture receipt 42: customer confirmed scope"),
    )
    .unwrap();
    let target = ResolutionTarget {
        record: pin("recommendation", 2),
        issue: ResolutionIssue::Question("Customer confirms scope".into()),
    };
    let p = f.resolution_publication(
        &resolution(target, ResolutionFinding::Satisfied),
        "resolution",
    );
    let before = cases.clone();
    let mut stale = verification();
    stale.fresh = false;
    assert_eq!(
        f.evaluate_resolution(&mut cases, &p, &stale),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
    f.evaluate_resolution(&mut cases, &p, &verification())
        .unwrap();
    let mut rec = recommendation(3);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.dependencies.push(pin("resolution", 1));
    }
    f.source(
        "resolved-recommendation",
        1,
        serde_json::to_string(&rec).unwrap(),
    );
    let p = f
        .apply(
            "a",
            "resolved-recommendation",
            publish(
                Version(1),
                None,
                ExchangeOperation::Propose,
                &["b", "c", "d"],
                "resolved-recommendation",
                vec![],
            ),
        )
        .unwrap()
        .object
        .unwrap();
    f.verified_access("a", &verification(), |a| {
        cases.import(&a, &"session".into(), &p)
    })
    .unwrap();
    let report = f
        .verified_access("a", &verification(), |a| {
            cases.consensus(&a, &pin("recommendation", 3))
        })
        .unwrap();
    assert_eq!(report.status, ConsensusStatus::Incomplete);
    assert!(report.unresolved.is_empty());
    // Every assessment now depends on the new recommendation and its proof.
    for id in ["a", "b", "c", "d"] {
        let doc = assessment(id, 1, 3, AssessmentStatus::Support);
        let key = format!("support-{id}");
        f.source(&key, 1, serde_json::to_string(&doc).unwrap());
        let audience: Vec<_> = ["a", "b", "c", "d"]
            .into_iter()
            .filter(|x| *x != id)
            .collect();
        let p = f
            .apply(
                id,
                &key,
                publish(
                    Version(1),
                    None,
                    ExchangeOperation::Assess,
                    &audience,
                    &key,
                    vec![],
                ),
            )
            .unwrap()
            .object
            .unwrap();
        f.verified_access(id, &verification(), |a| {
            cases.import(&a, &"session".into(), &p)
        })
        .unwrap();
    }
    assert_eq!(
        f.verified_access("a", &verification(), |a| cases
            .consensus(&a, &pin("recommendation", 3)))
            .unwrap()
            .status,
        ConsensusStatus::QualifiedConsensus
    );
}
