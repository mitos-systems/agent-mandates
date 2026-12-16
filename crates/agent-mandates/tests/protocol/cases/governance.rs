use super::*;

#[path = "governance/resolution.rs"]
mod resolution;

#[path = "governance/humans.rs"]
mod humans;

#[path = "governance/investigations.rs"]
mod investigations;

#[path = "governance/explanation.rs"]
mod explanation;
#[path = "governance/outcomes.rs"]
mod outcomes;

fn definition() -> CaseDefinition {
    CaseDefinition {
        owner: "a".into(),
        resource: "shared".into(),
        purpose: "exchange".into(),
        header: DecisionCase {
            pin: pin("case", 1),
            question: "Which feature should launch first?".into(),
            objectives: vec!["Meet customer needs within capacity".into()],
            priorities: vec![],
            roster: pin("roster", 1),
            participants: ["a", "b", "c", "d"]
                .into_iter()
                .map(|id| Participant {
                    principal: id.into(),
                    representatives: members(&[id]),
                    expertise: vec![id.into()],
                    affected_responsibilities: vec!["Launch".into()],
                    likely_knowledge: vec![],
                })
                .collect(),
            policy: ConsensusPolicy {
                pin: pin("consensus-policy", 1),
                required: ["a", "b", "c", "d"].into_iter().map(Into::into).collect(),
                required_perspectives: BTreeSet::new(),
                quorum: None,
                blocking_objections: true,
                decision_authority: BTreeSet::from([human("a")]),
            },
            deadline: time(45),
            closure_criteria: vec!["Record responsible human decision".into()],
            alternatives: vec![],
            investigations: vec![],
            recommendations: vec![],
            decisions: vec![],
        },
    }
}
fn recommendation(version: u64) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Recommendation(Recommendation {
            pin: pin("recommendation", version),
            question: pin("case", 1),
            alternatives: vec![pin("option", 1)],
            dependencies: vec![],
            conditions: vec![],
            unresolved: vec![],
            roster: pin("roster", 1),
            policy: pin("consensus-policy", 1),
        }),
        relationships: vec![],
    }
}
fn assessment(id: &str, version: u64, rec: u64, status: AssessmentStatus) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Assessment(Assessment {
            pin: pin(&format!("assessment-{id}"), version),
            principal: id.into(),
            representative: id.into(),
            recommendation: pin("recommendation", rec),
            dependencies: vec![],
            roster: pin("roster", 1),
            policy: pin("consensus-policy", 1),
            status,
            reasons: vec!["Assessed against declared objectives".into()],
            conditions: vec![],
            stale_because: vec![],
        }),
        relationships: vec![],
    }
}
impl Fixture {
    fn configure_case(
        &self,
        cases: &mut CaseWorkspace,
        who: &str,
        definition: CaseDefinition,
    ) -> Result<Pin, Error> {
        self.case_access(who, |a| {
            cases.configure(
                a.gate,
                &AuthenticatedHuman {
                    caller: human(who),
                    principal: who.into(),
                },
                definition,
            )
        })
    }
    fn publish_governed(
        &mut self,
        cases: &mut CaseWorkspace,
        id: &str,
        key: &str,
        doc: &CaseDocument,
    ) -> Result<Pin, Error> {
        self.source(key, 1, serde_json::to_string(doc).unwrap());
        let view = self.view(id);
        let audience: Vec<_> = view
            .participants
            .iter()
            .filter(|r| r.0 != id)
            .map(|r| r.0.as_str())
            .collect();
        let operation = match &doc.artifact {
            CaseArtifact::Interpretation(_) => ExchangeOperation::Interpret,
            CaseArtifact::Assessment(_) => ExchangeOperation::Assess,
            CaseArtifact::Evidence(_) => ExchangeOperation::Contribute,
            CaseArtifact::Investigation(_) => ExchangeOperation::RequestInvestigation,
            CaseArtifact::Contribution(v) if v.origin == OriginKind::Correction => {
                ExchangeOperation::Correct
            }
            CaseArtifact::Contribution(_) => ExchangeOperation::Contribute,
            CaseArtifact::Outcome(_) => ExchangeOperation::Contribute,
            _ => ExchangeOperation::Propose,
        };
        let p = self
            .apply(
                id,
                key,
                publish(view.roster, None, operation, &audience, key, vec![]),
            )
            .unwrap()
            .object
            .unwrap();
        self.case_access(id, |a| cases.import(&a, &"session".into(), &p))
    }
    fn consensus(&self, cases: &CaseWorkspace, version: u64) -> ConsensusReport {
        self.case_access("a", |a| {
            cases.consensus(&a, &pin("recommendation", version))
        })
        .unwrap()
    }
}
fn setup() -> (Fixture, CaseWorkspace) {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 64);
    f.configure_case(&mut cases, "a", definition()).unwrap();
    f.publish_governed(&mut cases, "a", "option", &option("option", vec![]))
        .unwrap();
    f.publish_governed(&mut cases, "a", "recommendation", &recommendation(1))
        .unwrap();
    (f, cases)
}

#[test]
fn header_requires_owner_and_checked_roster_policy_revisions() {
    let f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 16);
    let original = cases.clone();
    assert_eq!(
        f.configure_case(&mut cases, "b", definition()),
        Err(Error::Denied)
    );
    assert_eq!(cases, original);
    f.configure_case(&mut cases, "a", definition()).unwrap();
    let before = cases.clone();
    f.configure_case(&mut cases, "a", definition()).unwrap();
    assert_eq!(cases, before);
    let mut updated = definition();
    updated.header.pin.version = Version(2);
    updated.header.policy.quorum = Some(3);
    assert_eq!(
        f.configure_case(&mut cases, "a", updated.clone()),
        Err(Error::Stale)
    );
    updated.header.policy.pin.version = Version(2);
    f.configure_case(&mut cases, "a", updated).unwrap();
    let header = f.case_access("b", |a| cases.header(&a)).unwrap();
    assert_eq!(header.policy.quorum, Some(3));
    let restored: CaseWorkspace =
        serde_json::from_str(&serde_json::to_string(&cases).unwrap()).unwrap();
    assert_eq!(restored, cases);
}

#[test]
fn coverage_is_explicit_and_silence_abstention_or_pending_are_not_support() {
    let (mut f, mut cases) = setup();
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Incomplete);
    f.publish_governed(
        &mut cases,
        "a",
        "support-a",
        &assessment("a", 1, 1, AssessmentStatus::Support),
    )
    .unwrap();
    f.publish_governed(
        &mut cases,
        "b",
        "abstain-b",
        &assessment("b", 1, 1, AssessmentStatus::Abstention),
    )
    .unwrap();
    f.publish_governed(
        &mut cases,
        "c",
        "pending-c",
        &assessment("c", 1, 1, AssessmentStatus::Pending),
    )
    .unwrap();
    let report = f.consensus(&cases, 1);
    assert_eq!(report.supporters, BTreeSet::from(["a".into()]));
    assert_eq!(report.abstentions, BTreeSet::from(["b".into()]));
    assert_eq!(report.pending, BTreeSet::from(["c".into(), "d".into()]));
    for (id, version) in [("b", 2), ("c", 2), ("d", 1)] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("support-{id}"),
            &assessment(id, version, 1, AssessmentStatus::Support),
        )
        .unwrap();
    }
    assert_eq!(
        f.consensus(&cases, 1).status,
        ConsensusStatus::QualifiedConsensus
    );
    assert!(
        f.case_access("a", |a| cases.header(&a))
            .unwrap()
            .decisions
            .is_empty()
    );
}

#[test]
fn conditions_stay_conditional_and_recommendation_revision_requires_reassessment() {
    let (mut f, mut cases) = setup();
    for id in ["a", "b", "c"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("vote-{id}"),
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
    let report = f.consensus(&cases, 1);
    assert_eq!(report.status, ConsensusStatus::ConditionalConsensus);
    assert!(report.unresolved.contains("Customer confirms scope"));
    assert_eq!(
        f.publish_governed(
            &mut cases,
            "d",
            "erase-condition",
            &assessment("d", 2, 1, AssessmentStatus::Support)
        ),
        Err(Error::Denied)
    );
    f.publish_governed(&mut cases, "a", "rec-v2", &recommendation(2))
        .unwrap();
    let report = f.consensus(&cases, 2);
    assert_eq!(report.status, ConsensusStatus::Incomplete);
    assert_eq!(report.stale.len(), 4);
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Stale);
}

#[test]
fn a_second_assessment_identity_cannot_multiply_one_principals_support() {
    let (mut f, mut cases) = setup();
    f.publish_governed(
        &mut cases,
        "a",
        "first",
        &assessment("a", 1, 1, AssessmentStatus::Support),
    )
    .unwrap();
    let mut second = assessment("a", 1, 1, AssessmentStatus::Support);
    if let CaseArtifact::Assessment(a) = &mut second.artifact {
        a.pin.id = "extra-vote".into();
    }
    let before = cases.clone();
    assert_eq!(
        f.publish_governed(&mut cases, "a", "second", &second),
        Err(Error::Conflict)
    );
    assert_eq!(cases, before);
    let forged = assessment("b", 1, 1, AssessmentStatus::Support);
    assert_eq!(
        f.publish_governed(&mut cases, "a", "forged", &forged),
        Err(Error::Denied)
    );
}

#[test]
fn objections_block_and_removing_a_dissenter_stales_existing_conclusions() {
    let (mut f, mut cases) = setup();
    for id in ["a", "b", "c"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("vote-{id}"),
            &assessment(id, 1, 1, AssessmentStatus::Support),
        )
        .unwrap();
    }
    f.publish_governed(
        &mut cases,
        "d",
        "objection",
        &assessment("d", 1, 1, AssessmentStatus::Objection),
    )
    .unwrap();
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Blocked);
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised.header.roster.version = Version(2);
    revised.header.policy.pin.version = Version(2);
    revised
        .header
        .participants
        .retain(|p| p.principal != PrincipalRef::from("d"));
    revised.header.policy.required.remove(&"d".into());
    f.configure_case(&mut cases, "a", revised).unwrap();
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Stale);
    assert!(f.case_access("d", |a| cases.header(&a)).is_err());
    assert!(f.case_view(&cases, "d", &pin("option", 1)).is_err());
}

#[test]
fn quorum_is_labeled_and_missing_perspectives_do_not_disappear() {
    let (mut f, mut cases) = setup();
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised.header.policy.pin.version = Version(2);
    revised.header.policy.quorum = Some(3);
    revised.header.policy.blocking_objections = false;
    revised
        .header
        .policy
        .required_perspectives
        .insert("b".into());
    f.configure_case(&mut cases, "a", revised).unwrap();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.question.version = Version(2);
        r.policy.version = Version(2);
    }
    f.publish_governed(&mut cases, "a", "rec-v2", &rec).unwrap();
    for id in ["a", "b", "c", "d"] {
        let mut a = assessment(
            id,
            1,
            2,
            if id == "d" {
                AssessmentStatus::Objection
            } else {
                AssessmentStatus::Support
            },
        );
        if let CaseArtifact::Assessment(v) = &mut a.artifact {
            v.policy.version = Version(2);
        }
        f.publish_governed(&mut cases, id, &format!("vote-{id}"), &a)
            .unwrap();
    }
    let report = f.consensus(&cases, 2);
    assert_eq!(report.status, ConsensusStatus::QuorumSupported);
    assert_eq!(report.objections, BTreeSet::from(["d".into()]));
    assert!(report.missing_perspectives.is_empty());
}

#[test]
fn case_deadline_and_revoked_authority_cannot_produce_fresh_consensus() {
    let (mut f, mut cases) = setup();
    for id in ["a", "b", "c", "d"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("vote-{id}"),
            &assessment(id, 1, 1, AssessmentStatus::Support),
        )
        .unwrap();
    }
    assert_eq!(
        f.consensus(&cases, 1).status,
        ConsensusStatus::QualifiedConsensus
    );
    f.now = time(45);
    assert_eq!(f.consensus(&cases, 1).status, ConsensusStatus::Stale);
    f.auth.fresh = false;
    assert!(
        f.case_access("a", |a| cases.consensus(&a, &pin("recommendation", 1)))
            .is_err()
    );
}

#[test]
fn missing_required_perspective_prevents_consensus_even_with_all_votes() {
    let (mut f, mut cases) = setup();
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised.header.policy.pin.version = Version(2);
    revised
        .header
        .policy
        .required_perspectives
        .insert("regulatory".into());
    f.configure_case(&mut cases, "a", revised).unwrap();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(v) = &mut rec.artifact {
        v.question.version = Version(2);
        v.policy.version = Version(2);
    }
    f.publish_governed(&mut cases, "a", "rec-v2", &rec).unwrap();
    for id in ["a", "b", "c", "d"] {
        let mut a = assessment(id, 1, 2, AssessmentStatus::Support);
        if let CaseArtifact::Assessment(v) = &mut a.artifact {
            v.policy.version = Version(2);
        }
        f.publish_governed(&mut cases, id, &format!("vote-{id}"), &a)
            .unwrap();
    }
    let report = f.consensus(&cases, 2);
    assert_eq!(report.supporters.len(), 4);
    assert_eq!(report.status, ConsensusStatus::Incomplete);
    assert_eq!(
        report.missing_perspectives,
        BTreeSet::from(["regulatory".into()])
    );
}

#[test]
fn unresolved_recommendation_questions_cannot_be_erased_by_revision() {
    let (mut f, mut cases) = setup();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(v) = &mut rec.artifact {
        v.unresolved
            .push("Does the customer need this feature?".into());
    }
    f.publish_governed(&mut cases, "a", "uncertain", &rec)
        .unwrap();
    for id in ["a", "b", "c", "d"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("vote-{id}"),
            &assessment(id, 1, 2, AssessmentStatus::Support),
        )
        .unwrap();
    }
    assert_eq!(
        f.consensus(&cases, 2).status,
        ConsensusStatus::ConditionalConsensus
    );
    let before = cases.clone();
    assert_eq!(
        f.publish_governed(&mut cases, "a", "erase-unknown", &recommendation(3)),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
}

#[test]
fn configuration_clock_and_metadata_bounds_leave_previous_header_unchanged() {
    let (mut f, mut cases) = setup();
    let mut too_large = definition();
    too_large.header.pin.version = Version(2);
    too_large.header.question = "x".repeat(MAX_CASE_HEADER_BYTES);
    let before = cases.clone();
    assert_eq!(
        f.configure_case(&mut cases, "a", too_large),
        Err(Error::Limit)
    );
    assert_eq!(cases, before);
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    f.now = time(5);
    f.configure_case(&mut cases, "a", revised).unwrap();
    f.now = time(4);
    assert_eq!(f.case_access("a", |a| cases.header(&a)), Err(Error::Clock));
}

#[test]
fn declared_priorities_cannot_be_omitted_and_corrections_stale_recommendations() {
    let (mut f, mut cases) = setup();
    let mut priority = evidence("priority", 1);
    if let CaseArtifact::Evidence(v) = &mut priority.artifact {
        v.provenance.audience.principals =
            ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
        v.uncertainty = None;
    }
    f.publish_governed(&mut cases, "a", "priority", &priority)
        .unwrap();
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised.header.priorities.push(pin("priority", 1));
    f.configure_case(&mut cases, "a", revised).unwrap();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(v) = &mut rec.artifact {
        v.question.version = Version(2);
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "omit-priority", &rec),
        Err(Error::Invalid)
    );
    if let CaseArtifact::Recommendation(v) = &mut rec.artifact {
        v.dependencies.push(pin("priority", 1));
    }
    f.publish_governed(&mut cases, "a", "with-priority", &rec)
        .unwrap();
    assert_ne!(f.consensus(&cases, 2).status, ConsensusStatus::Stale);
    if let CaseArtifact::Evidence(v) = &mut priority.artifact {
        v.pin.version = Version(2);
        v.claim = "Priority changed".into();
    }
    f.publish_governed(&mut cases, "a", "priority-correction", &priority)
        .unwrap();
    assert_eq!(f.consensus(&cases, 2).status, ConsensusStatus::Stale);
    assert!(f.case_view(&cases, "b", &pin("option", 1)).unwrap().current);
}

#[test]
fn correcting_an_assessment_still_requires_assessment_authority() {
    let (mut f, mut cases) = setup();
    f.publish_governed(
        &mut cases,
        "d",
        "first-vote",
        &assessment("d", 1, 1, AssessmentStatus::Objection),
    )
    .unwrap();
    f.revise("d", |m| {
        m.scope.operations.remove(&Operation::Assess);
    });
    let revised = assessment("d", 2, 1, AssessmentStatus::Support);
    f.source("correct-vote", 1, serde_json::to_string(&revised).unwrap());
    let p = f
        .apply(
            "d",
            "correct-vote",
            publish(
                Version(1),
                None,
                ExchangeOperation::Correct,
                &["a", "b", "c"],
                "correct-vote",
                vec![],
            ),
        )
        .unwrap()
        .object
        .unwrap();
    let before = cases.clone();
    assert_eq!(
        f.case_access("d", |a| cases.import(&a, &"session".into(), &p)),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
    assert!(
        !f.consensus(&cases, 1)
            .supporters
            .contains(&PrincipalRef::from("d"))
    );
}

#[test]
fn case_import_advances_the_clock() {
    let (mut f, mut cases) = setup();
    let mut doc = evidence("later", 1);
    if let CaseArtifact::Evidence(e) = &mut doc.artifact {
        e.provenance.recorded_at = time(10);
    }
    let p = f.publish_case("later-src", &doc, &["b"]);
    f.now = time(10);
    let pin = f.import_case(&mut cases, &p).unwrap();
    f.now = time(2);
    assert_eq!(f.case_view(&cases, "a", &pin), Err(Error::Clock));
}

#[test]
fn owner_can_transfer_a_recommendation_after_the_author_loses_scope() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 64);
    f.configure_case(&mut cases, "a", definition()).unwrap();
    f.publish_governed(&mut cases, "a", "option", &option("option", vec![]))
        .unwrap();
    f.publish_governed(&mut cases, "b", "recommendation", &recommendation(1))
        .unwrap();
    f.publish_governed(
        &mut cases,
        "d",
        "vote",
        &assessment("d", 1, 1, AssessmentStatus::Support),
    )
    .unwrap();
    f.revise("b", |m| {
        m.scope.operations.remove(&Operation::Propose);
    });
    assert!(f.case_view(&cases, "a", &pin("recommendation", 1)).is_err());
    assert_eq!(
        f.publish_governed(&mut cases, "c", "handover", &recommendation(2)),
        Err(Error::Denied)
    );
    let mut doc = recommendation(1);
    if let CaseArtifact::Recommendation(rec) = &mut doc.artifact {
        rec.pin = pin("replacement", 1);
    }
    assert_eq!(
        f.publish_governed(&mut cases, "c", "new-rec", &doc),
        Err(Error::Conflict)
    );
    let publication = f
        .view("c")
        .objects
        .into_iter()
        .find(|o| {
            o.author == RepresentativeId::from("c")
                && o.text == serde_json::to_string(&recommendation(2)).unwrap()
        })
        .unwrap()
        .pin;
    let transfer = |cases: &mut CaseWorkspace, who: &str, case, previous| {
        f.case_access("c", |access| {
            cases.import_successor(
                &access,
                &"session".into(),
                &publication,
                &AuthenticatedHuman {
                    caller: human(who),
                    principal: who.into(),
                },
                &pin("case", case),
                &pin("recommendation", previous),
            )
        })
    };
    let before = cases.clone();
    assert_eq!(transfer(&mut cases, "d", 1, 1), Err(Error::Denied));
    assert_eq!(transfer(&mut cases, "a", 2, 1), Err(Error::Stale));
    assert_eq!(transfer(&mut cases, "a", 1, 2), Err(Error::Stale));
    assert_eq!(cases, before);
    let new = transfer(&mut cases, "a", 1, 1).unwrap();
    assert_eq!(transfer(&mut cases, "a", 1, 1), Ok(new.clone()));
    assert_eq!(
        f.case_view(&cases, "a", &new).unwrap().author,
        RepresentativeId::from("c")
    );
    assert!(f.consensus(&cases, 2).supporters.is_empty());
    f.publish_governed(
        &mut cases,
        "d",
        "vote-again",
        &assessment("d", 2, 2, AssessmentStatus::Support),
    )
    .unwrap();
    assert!(f.consensus(&cases, 2).supporters.contains(&"d".into()));
}
