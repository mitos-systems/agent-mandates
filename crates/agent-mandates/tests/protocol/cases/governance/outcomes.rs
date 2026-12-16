use super::*;
struct Verifier(Evidence);
impl CaseObservationVerifier for Verifier {
    fn policy(&self) -> Pin {
        pin("observation-verifier", 1)
    }
    fn attest(&self, input: &ObservationInput) -> Option<Pin> {
        // The test adapter owns its expected source receipt independently of the
        // submitted publication, including exact claim, author and timestamps.
        (input.evidence == self.0).then(|| pin("measurement-receipt", self.0.pin.version.0))
    }
}
fn authority() -> VerificationAuthority {
    VerificationAuthority {
        fresh: true,
        verifiers: BTreeMap::from([("observation-verifier".into(), Version(1))]),
    }
}
fn all_provenance() -> Provenance {
    let mut p = provenance();
    p.audience.principals = ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
    p
}
fn observation(version: u64, at: u64) -> Evidence {
    let mut provenance = all_provenance();
    provenance.observed_at = Some(time(at));
    Evidence {
        pin: pin("observation", version),
        kind: EvidenceKind::Observation,
        claim: format!("Measured output: {} units", version * 12),
        provenance,
        dependencies: vec![],
        uncertainty: None,
    }
}
impl Fixture {
    fn outcome_access<T>(
        &self,
        reader: &str,
        verification: &VerificationAuthority,
        action: impl FnOnce(CaseAccess<'_, '_>) -> T,
    ) -> T {
        action(CaseAccess {
            exchanges: &self.book,
            information: &self.info,
            gate: &InformationGate {
                registry: &self.registry,
                authority: &self.auth,
                now: &self.now,
            },
            caller: &actor(reader),
            reader: &reader.into(),
            verification: Some(verification),
        })
    }
    fn publish_observation(
        &mut self,
        cases: &mut CaseWorkspace,
        evidence: Evidence,
        key: &str,
    ) -> Result<Pin, Error> {
        let publication = self.publish_case(
            key,
            &CaseDocument {
                artifact: CaseArtifact::Evidence(evidence.clone()),
                relationships: vec![],
            },
            &["b", "c", "d"],
        );
        self.outcome_access("a", &authority(), |a| {
            cases.import_observed(&a, &"session".into(), &publication, &Verifier(evidence))
        })
    }
    fn review_outcome(
        &mut self,
        cases: &mut CaseWorkspace,
        review: OutcomeReview,
        key: &str,
    ) -> Result<Pin, Error> {
        let p = self.publish_case(
            key,
            &CaseDocument {
                artifact: CaseArtifact::Outcome(review),
                relationships: vec![],
            },
            &["b", "c", "d"],
        );
        self.outcome_access("a", &authority(), |a| {
            cases.import(&a, &"session".into(), &p)
        })
    }
    fn decide_outcome_case(
        &self,
        cases: &mut CaseWorkspace,
        rec: u64,
        selected: u64,
        key: &str,
    ) -> Pin {
        let person = AuthenticatedHuman {
            caller: human("a"),
            principal: "a".into(),
        };
        self.outcome_access("a", &authority(), |a| {
            let review = cases.prepare_decision(
                &a,
                &person,
                &pin("recommendation", rec),
                vec![pin("option", selected)],
            )?;
            cases.decide(
                &a,
                &person,
                key,
                MakeDecision {
                    supersedes: review.previous_decision.clone(),
                    review,
                    rationale: "Explicit responsible human choice".into(),
                },
            )
        })
        .unwrap()
    }
}
fn review(decision: Pin) -> OutcomeReview {
    OutcomeReview { pin: pin("outcome", 1), decision, predicted: vec![pin("option", 1)], observed: vec![pin("observation", 1)],
        conclusions: "Compare the observed result with the original chosen alternative; this is interpretation, not execution authority".into(), provenance: all_provenance() }
}
#[test]
fn observation_requires_the_current_independent_source_attester() {
    let (mut f, mut cases) = setup();
    let evidence = observation(1, 1);
    let p = f.publish_case(
        "measurement-source",
        &CaseDocument {
            artifact: CaseArtifact::Evidence(evidence.clone()),
            relationships: vec![],
        },
        &["b", "c", "d"],
    );
    let before = cases.clone();
    assert_eq!(
        f.case_access("a", |a| cases.import(&a, &"session".into(), &p)),
        Err(Error::Denied)
    );
    let mut false_receipt = evidence.clone();
    false_receipt.claim = "Other measurement".into();
    assert_eq!(
        f.outcome_access("a", &authority(), |a| cases.import_observed(
            &a,
            &"session".into(),
            &p,
            &Verifier(false_receipt)
        )),
        Err(Error::Denied)
    );
    let mut stale = authority();
    stale.fresh = false;
    assert_eq!(
        f.outcome_access("a", &stale, |a| cases.import_observed(
            &a,
            &"session".into(),
            &p,
            &Verifier(evidence.clone())
        )),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
    f.outcome_access("a", &authority(), |a| {
        cases.import_observed(&a, &"session".into(), &p, &Verifier(evidence))
    })
    .unwrap();
    let mut changed = authority();
    changed
        .verifiers
        .insert("observation-verifier".into(), Version(2));
    assert!(
        !f.outcome_access("b", &changed, |a| cases.view(&a, &pin("observation", 1)))
            .unwrap()
            .current
    );
}
#[test]
fn outcome_cannot_substitute_predictions_assertions_or_predecision_measurements() {
    for bad in ["prediction", "assertion", "earlier", "duplicate"] {
        let (mut f, mut cases) = setup();
        let decision = f.decide_outcome_case(&mut cases, 1, 1, "decide");
        let mut observed = observation(1, if bad == "earlier" { 0 } else { 1 });
        if bad == "assertion" {
            observed.kind = EvidenceKind::Assertion;
            f.publish_governed(
                &mut cases,
                "a",
                "assertion",
                &CaseDocument {
                    artifact: CaseArtifact::Evidence(observed),
                    relationships: vec![],
                },
            )
            .unwrap();
        } else {
            f.publish_observation(&mut cases, observed, "observed")
                .unwrap();
        }
        let mut proposed = review(decision);
        if bad == "prediction" {
            proposed.predicted = vec![pin("observation", 1)];
        }
        if bad == "duplicate" {
            proposed.observed.push(pin("observation", 1));
        }
        let before = cases.clone();
        assert!(
            f.review_outcome(&mut cases, proposed, "review").is_err(),
            "{bad}"
        );
        assert_eq!(cases, before);
    }
}
#[test]
fn review_flags_but_never_rewrites_decision_and_historical_predictions_survive_revision() {
    let (mut f, mut cases) = setup();
    let decision = f.decide_outcome_case(&mut cases, 1, 1, "first");
    let original = f
        .outcome_access("b", &authority(), |a| cases.decision(&a, &decision))
        .unwrap();
    assert!(!original.review_required);
    f.publish_observation(&mut cases, observation(1, 1), "observed")
        .unwrap();
    let reviewed = f
        .review_outcome(&mut cases, review(decision.clone()), "review")
        .unwrap();
    let after = f
        .outcome_access("b", &authority(), |a| cases.decision(&a, &decision))
        .unwrap();
    assert!(after.review_required);
    assert_eq!(after.record, original.record);
    assert_eq!(after.reviewed, original.reviewed);
    let mut revised = option("option", vec![]);
    let CaseArtifact::Alternative(o) = &mut revised.artifact else {
        unreachable!()
    };
    o.pin.version = Version(2);
    o.title = "Revised prediction".into();
    f.publish_governed(&mut cases, "a", "new-option", &revised)
        .unwrap();
    let outcome = f
        .outcome_access("b", &authority(), |a| cases.outcome(&a, &reviewed))
        .unwrap();
    assert!(outcome.current);
    assert_eq!(outcome.predicted[0].title, "Deliver feature");
    assert_eq!(outcome.predicted[0].pin.version, Version(1));
    assert_eq!(outcome.observed[0].kind, EvidenceKind::Observation);
    // A new review can also be admitted after the original prediction is stale.
    let mut later = review(decision.clone());
    later.pin = pin("later-outcome", 1);
    f.review_outcome(&mut cases, later, "later-review").unwrap();
    let mut rec = recommendation(2);
    let CaseArtifact::Recommendation(r) = &mut rec.artifact else {
        unreachable!()
    };
    r.alternatives = vec![pin("option", 2)];
    r.dependencies = vec![reviewed.clone()];
    // The new recommendation uses current reviewed observations, never rewrites
    // which alternative or uncertainty the original human had selected.
    let p = f.publish_case("new-recommendation", &rec, &["b", "c", "d"]);
    f.outcome_access("a", &authority(), |a| {
        cases.import(&a, &"session".into(), &p)
    })
    .unwrap();
    let next = f.decide_outcome_case(&mut cases, 2, 2, "second");
    let historical = f
        .outcome_access("b", &authority(), |a| cases.decision(&a, &decision))
        .unwrap();
    assert_eq!(historical.superseded_by, Some(next));
    assert_eq!(historical.record, original.record);
    let bytes = serde_json::to_vec(&cases).unwrap();
    let restored: CaseWorkspace = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        f.outcome_access("b", &authority(), |a| restored.outcome(&a, &reviewed))
            .unwrap(),
        outcome
    );
    // Historical links are not live dependencies, but still require permission.
    // Erasing the old source must also deny an indirect recommendation read.
    f.with(|_, information, gate| {
        information.erase_source(gate, &human("a"), "erase-prediction", pin("option", 1))
    })
    .unwrap();
    assert!(
        f.outcome_access("b", &authority(), |a| restored.outcome(&a, &reviewed))
            .is_err()
    );
    assert!(
        f.outcome_access("b", &authority(), |a| restored
            .view(&a, &pin("recommendation", 2)))
            .is_err()
    );
}
#[test]
fn outcome_is_immutable_and_changed_observation_or_missing_source_cannot_look_current() {
    let (mut f, mut cases) = setup();
    let decision = f.decide_outcome_case(&mut cases, 1, 1, "decide");
    f.publish_observation(&mut cases, observation(1, 1), "observed")
        .unwrap();
    let record = review(decision);
    let reviewed = f
        .review_outcome(&mut cases, record.clone(), "review")
        .unwrap();
    let mut changed = authority();
    changed
        .verifiers
        .insert("observation-verifier".into(), Version(2));
    assert!(
        !f.outcome_access("b", &changed, |a| cases.outcome(&a, &reviewed))
            .unwrap()
            .current
    );
    let mut edited = record.clone();
    edited.pin.version = Version(2);
    edited.conclusions = "Rewrite history".into();
    assert!(f.review_outcome(&mut cases, edited, "edit").is_err());
    f.publish_observation(&mut cases, observation(2, 1), "new-observation")
        .unwrap();
    let outcome = f
        .outcome_access("b", &authority(), |a| cases.outcome(&a, &reviewed))
        .unwrap();
    assert!(!outcome.current);
    assert_eq!(outcome.record, record);
    f.with(|_, information, gate| {
        information.erase_source(gate, &human("a"), "erase-observation", pin("observed", 1))
    })
    .unwrap();
    assert!(
        f.outcome_access("b", &authority(), |a| cases.outcome(&a, &reviewed))
            .is_err()
    );
}
