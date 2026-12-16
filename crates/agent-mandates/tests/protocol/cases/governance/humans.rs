use super::*;

fn person(id: &str) -> AuthenticatedHuman {
    AuthenticatedHuman {
        caller: human(id),
        principal: id.into(),
    }
}
impl Fixture {
    fn decision_review(
        &self,
        cases: &CaseWorkspace,
        rec: u64,
        selected: Vec<Pin>,
    ) -> DecisionReview {
        self.case_access("a", |a| {
            cases.prepare_decision(&a, &person("a"), &pin("recommendation", rec), selected)
        })
        .unwrap()
    }
    fn make_decision(
        &self,
        cases: &mut CaseWorkspace,
        key: &str,
        request: MakeDecision,
    ) -> Result<Pin, Error> {
        self.case_access("a", |a| cases.decide(&a, &person("a"), key, request))
    }
    fn decision_view(&self, cases: &CaseWorkspace, decision: &Pin) -> DecisionView {
        self.case_access("b", |a| cases.decision(&a, decision))
            .unwrap()
    }
    fn preference_source(&mut self, version: u64, text: &str) -> Pin {
        if version == 1 {
            self.with(|_, info, gate| {
                info.put_policy(
                    gate,
                    &human("a"),
                    "personal-policy",
                    InformationPolicy {
                        pin: pin("personal-policy", 1),
                        owner: "a".into(),
                        readers: Readers::Representatives(members(&["a"])),
                        purposes: BTreeSet::from(["exchange".into()]),
                        disclose_to: BTreeSet::new(),
                    },
                )
            })
            .unwrap();
        }
        self.with(|_, info, gate| {
            info.human_input(
                gate,
                &person("a"),
                &format!("preference-{version}"),
                HumanInput {
                    pin: pin("preference", version),
                    representative: "a".into(),
                    resource: "private-a".into(),
                    policy: "personal-policy".into(),
                    kind: HumanInteractionKind::ChangedPreference,
                    text: text.into(),
                },
            )
        })
        .unwrap()
        .object
    }
    fn bind_position(&self, cases: &mut CaseWorkspace, source: Pin) -> Result<Pin, Error> {
        self.case_access("a", |a| {
            cases.record_position(a.gate, a.information, &person("a"), &"a".into(), source)
        })
    }
    fn set_paused(&mut self, paused: bool) {
        let expected = self.registry.representative(&"a".into()).unwrap().version;
        self.registry
            .apply(
                &human("a"),
                &self.auth,
                &self.now,
                if paused { "pause" } else { "resume" },
                Command::Transition {
                    id: "a".into(),
                    expected,
                    to: if paused {
                        Lifecycle::Paused
                    } else {
                        Lifecycle::Active
                    },
                },
            )
            .unwrap();
    }
}
fn submission(review: DecisionReview) -> MakeDecision {
    MakeDecision {
        supersedes: review.previous_decision.clone(),
        review,
        rationale: "Proceed despite the recorded trade-offs; the responsible human accepts them"
            .into(),
    }
}

#[test]
fn private_human_preference_is_distinct_from_company_assessment_and_never_copied_shared() {
    let (mut f, mut cases) = setup();
    let source = f.preference_source(
        1,
        "PRIVATE: I prefer another option, despite supporting this company compromise",
    );
    f.bind_position(&mut cases, source.clone()).unwrap();
    for id in ["a", "b", "c", "d"] {
        f.publish_governed(
            &mut cases,
            id,
            &format!("support-{id}"),
            &assessment(id, 1, 1, AssessmentStatus::Support),
        )
        .unwrap();
    }
    assert_eq!(
        f.consensus(&cases, 1).status,
        ConsensusStatus::QualifiedConsensus
    );
    let own = f
        .case_access("a", |a| cases.agent_position(&a))
        .unwrap()
        .unwrap();
    assert_eq!(own.human, human("a"));
    assert!(own.preference.starts_with("PRIVATE:"));
    assert!(
        f.case_access("b", |a| cases.agent_position(&a))
            .unwrap()
            .is_none()
    );
    assert!(
        !serde_json::to_string(&cases)
            .unwrap()
            .contains("I prefer another")
    );
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    assert!(!serde_json::to_string(&review).unwrap().contains("PRIVATE:"));
    assert!(
        f.case_access("a", |a| cases.header(&a))
            .unwrap()
            .decisions
            .is_empty()
    );
    let forged = AuthenticatedHuman {
        caller: actor("a"),
        principal: "a".into(),
    };
    assert_eq!(
        f.case_access("a", |a| cases.record_position(
            a.gate,
            a.information,
            &forged,
            &"a".into(),
            source
        )),
        Err(Error::Denied)
    );
}

#[test]
fn continuing_human_position_updates_work_while_agent_is_paused() {
    let (mut f, mut cases) = setup();
    let source = f.preference_source(1, "Prefer option one");
    f.bind_position(&mut cases, source).unwrap();
    f.set_paused(true);
    let changed = f.preference_source(2, "Prefer option two now");
    f.bind_position(&mut cases, changed).unwrap();
    assert_eq!(
        f.case_access("a", |a| cases.human_position(
            a.gate,
            a.information,
            &person("a")
        ))
        .unwrap()
        .unwrap()
        .preference,
        "Prefer option two now"
    );
    assert!(f.case_access("a", |a| cases.agent_position(&a)).is_err());
    f.set_paused(false);
    assert_eq!(
        f.case_access("a", |a| cases.agent_position(&a))
            .unwrap()
            .unwrap()
            .preference,
        "Prefer option two now"
    );
    let newest = f.preference_source(3, "Preference changed again");
    assert!(f.case_access("a", |a| cases.agent_position(&a)).is_err());
    f.bind_position(&mut cases, newest).unwrap();
    assert_eq!(
        f.case_access("a", |a| cases.agent_position(&a))
            .unwrap()
            .unwrap()
            .pin
            .version,
        Version(3)
    );
}

#[test]
fn responsible_human_can_decide_despite_dissent_without_changing_delivery_or_resources() {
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
    f.publish_governed(
        &mut cases,
        "d",
        "object",
        &assessment("d", 1, 1, AssessmentStatus::Objection),
    )
    .unwrap();
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    assert_eq!(review.consensus.status, ConsensusStatus::Blocked);
    let external_before = (f.registry.clone(), f.info.clone(), f.book.clone());
    let decision = f
        .make_decision(&mut cases, "explicit-decision", submission(review))
        .unwrap();
    assert_eq!(
        (f.registry.clone(), f.info.clone(), f.book.clone()),
        external_before
    );
    let view = f.decision_view(&cases, &decision);
    assert_eq!(view.record.human, human("a"));
    assert_eq!(view.record.dissent, vec![pin("assessment-d", 1)]);
    assert_eq!(
        view.record.overridden_recommendations,
        vec![pin("recommendation", 1)]
    );
    assert!(!view.review_required);
    assert_eq!(
        f.case_access("a", |a| cases.header(&a)).unwrap().decisions,
        vec![decision]
    );
}

#[test]
fn consensus_review_or_forged_human_cannot_authorize_a_decision() {
    let (f, mut cases) = setup();
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    let request = submission(review);
    let before = cases.clone();
    let forged = AuthenticatedHuman {
        caller: actor("a"),
        principal: "a".into(),
    };
    assert_eq!(
        f.case_access("a", |a| cases.decide(
            &a,
            &forged,
            "agent-forgery",
            request.clone()
        )),
        Err(Error::Denied)
    );
    assert_eq!(
        f.case_access("b", |a| cases.decide(
            &a,
            &person("b"),
            "unappointed-human",
            request
        )),
        Err(Error::Denied)
    );
    assert_eq!(cases, before);
}

#[test]
fn exact_review_retries_restart_and_private_key_handling() {
    let (mut f, mut cases) = setup();
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    let request = submission(review);
    let key = "PRIVATE RETRY LABEL";
    let first = f.make_decision(&mut cases, key, request.clone()).unwrap();
    let mut restored: CaseWorkspace =
        serde_json::from_str(&serde_json::to_string(&cases).unwrap()).unwrap();
    assert_eq!(
        f.make_decision(&mut restored, key, request.clone())
            .unwrap(),
        first
    );
    assert_eq!(restored, cases);
    assert!(!serde_json::to_string(&restored).unwrap().contains(key));
    let mut changed = request.clone();
    changed.rationale = "Different rationale".into();
    assert_eq!(
        f.make_decision(&mut restored, key, changed),
        Err(Error::Conflict)
    );
    assert_eq!(
        f.make_decision(&mut restored, "second-click", request),
        Err(Error::Stale)
    );
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    f.publish_governed(
        &mut cases,
        "b",
        "late-objection",
        &assessment("b", 1, 1, AssessmentStatus::Objection),
    )
    .unwrap();
    let before = cases.clone();
    assert_eq!(
        f.make_decision(&mut cases, "outdated-review", submission(review)),
        Err(Error::Stale)
    );
    assert_eq!(cases, before);
    assert!(f.decision_view(&cases, &first).review_required);
}

#[test]
fn correction_flags_immutable_decision_and_new_decision_explicitly_supersedes_it() {
    let (mut f, mut cases) = setup();
    let mut ev = evidence("material-evidence", 1);
    if let CaseArtifact::Evidence(e) = &mut ev.artifact {
        e.provenance.audience.principals =
            ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
        e.uncertainty = None;
    }
    f.publish_governed(&mut cases, "a", "evidence", &ev)
        .unwrap();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.dependencies.push(pin("material-evidence", 1));
    }
    f.publish_governed(&mut cases, "a", "rec2", &rec).unwrap();
    let review = f.decision_review(&cases, 2, vec![pin("option", 1)]);
    let first = f
        .make_decision(&mut cases, "first", submission(review))
        .unwrap();
    let original = f.decision_view(&cases, &first).record;
    if let CaseArtifact::Evidence(e) = &mut ev.artifact {
        e.pin.version = Version(2);
        e.claim = "Corrected material fact".into();
    }
    f.publish_governed(&mut cases, "a", "correction", &ev)
        .unwrap();
    let view = f.decision_view(&cases, &first);
    assert!(view.review_required);
    assert_eq!(view.record, original);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.pin.version = Version(3);
        r.dependencies = vec![pin("material-evidence", 2)];
    }
    f.publish_governed(&mut cases, "a", "rec3", &rec).unwrap();
    let review = f.decision_review(&cases, 3, vec![pin("option", 1)]);
    let mut bad = submission(review.clone());
    bad.supersedes = None;
    assert_eq!(
        f.make_decision(&mut cases, "missing-supersession", bad),
        Err(Error::Invalid)
    );
    let second = f
        .make_decision(&mut cases, "replacement", submission(review))
        .unwrap();
    assert_eq!(
        f.decision_view(&cases, &second).record.supersedes,
        Some(first.clone())
    );
    assert_eq!(f.decision_view(&cases, &first).record, original);
    assert_eq!(f.decision_view(&cases, &first).superseded_by, Some(second));
}

#[test]
fn human_can_select_another_shared_option_but_private_options_do_not_enter_shared_review() {
    let (mut f, mut cases) = setup();
    let mut private = option("private-option", vec![]);
    if let CaseArtifact::Alternative(a) = &mut private.artifact {
        a.title = "PRIVATE OPTION SENTINEL".into();
    }
    let p = f.publish_case("private-option", &private, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert_eq!(
        f.case_access("a", |a| cases.prepare_decision(
            &a,
            &person("a"),
            &pin("recommendation", 1),
            vec![pin("private-option", 1)]
        )),
        Err(Error::Denied)
    );
    f.publish_governed(
        &mut cases,
        "b",
        "different-option",
        &option("different-option", vec![]),
    )
    .unwrap();
    let review = f.decision_review(&cases, 1, vec![pin("different-option", 1)]);
    assert!(!review.alternatives.contains(&pin("private-option", 1)));
    assert!(
        !serde_json::to_string(&review)
            .unwrap()
            .contains("PRIVATE OPTION SENTINEL")
    );
    let decision = f
        .make_decision(&mut cases, "different-choice", submission(review))
        .unwrap();
    let view = f.decision_view(&cases, &decision);
    assert_eq!(view.record.selected, vec![pin("different-option", 1)]);
    assert_eq!(
        view.record.overridden_recommendations,
        vec![pin("recommendation", 1)]
    );
}

#[test]
fn a_case_revision_after_human_review_rejects_the_old_decision_submission() {
    let (f, mut cases) = setup();
    let review = f.decision_review(&cases, 1, vec![pin("option", 1)]);
    let mut revised = definition();
    revised.header.pin.version = Version(2);
    revised
        .header
        .objectives
        .push("New strategic objective".into());
    f.configure_case(&mut cases, "a", revised).unwrap();
    let before = cases.clone();
    assert_eq!(
        f.make_decision(&mut cases, "old-case", submission(review)),
        Err(Error::Stale)
    );
    assert_eq!(cases, before);
}
