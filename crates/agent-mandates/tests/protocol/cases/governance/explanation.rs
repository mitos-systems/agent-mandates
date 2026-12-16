use super::*;

fn audience() -> Audience {
    Audience {
        principals: ["a", "b", "c", "d"].into_iter().map(Into::into).collect(),
        purpose: "exchange".into(),
        policy: pin("policy", 1),
    }
}
fn contribution(id: &str, who: &str, origin: OriginKind, lineage: Vec<Pin>) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Contribution(Contribution {
            pin: pin(id, 1),
            content: "Use incremental aggregation to reduce refresh cost".into(),
            origin,
            attribution: Attribution::Known(BTreeSet::from([actor(who)])),
            private_source: None,
            audience: audience(),
            lineage,
            correction_of: None,
        }),
        relationships: vec![],
    }
}
impl Fixture {
    fn publish_human_contribution(
        &mut self,
        cases: &mut CaseWorkspace,
        key: &str,
        document: &CaseDocument,
        kind: HumanInteractionKind,
    ) -> Result<Pin, Error> {
        self.with(|_, i, g| {
            i.put_policy(
                g,
                &human("a"),
                "idea-private",
                InformationPolicy {
                    pin: pin("idea-private", 1),
                    owner: "a".into(),
                    readers: Readers::Representatives(members(&["a"])),
                    purposes: BTreeSet::from(["exchange".into()]),
                    disclose_to: BTreeSet::new(),
                },
            )
        })
        .unwrap();
        let source = pin(&format!("private-{key}"), 1);
        self.with(|_, i, g| i.human_input(g, &AuthenticatedHuman { caller: human("a"), principal: "a".into() }, &format!("input-{key}"), HumanInput {
            pin: source.clone(), representative: "a".into(), resource: "private-a".into(), policy: "idea-private".into(), kind, text: "PRIVATE SENTINEL: personal context and the idea behind the permitted public contribution".into(),
        })).unwrap();
        let CaseArtifact::Contribution(c) = &document.artifact else {
            unreachable!()
        };
        let draft = ReviewDraft {
            pin: pin(&format!("review-{key}"), 1),
            representative: "a".into(),
            recipients: members(&["b", "c", "d"]),
            resource: "shared".into(),
            purpose: "exchange".into(),
            route: MessageRoute::SharedContribution,
            text: serde_json::to_string(document).unwrap(),
            sources: vec![source],
            attribution: c.attribution.clone(),
            expires_at: time(40),
        };
        self.with(|_, i, g| {
            i.review_draft(
                g,
                &AuthenticatedHuman {
                    caller: human("a"),
                    principal: "a".into(),
                },
                &format!("review-{key}"),
                draft,
            )
        })
        .unwrap();
        let p = self
            .apply(
                "a",
                key,
                ExchangeCommand::Publish {
                    roster: Version(1),
                    object: None,
                    operation: if c.origin == OriginKind::Correction {
                        ExchangeOperation::Correct
                    } else {
                        ExchangeOperation::Contribute
                    },
                    recipients: members(&["b", "c", "d"]),
                    dependencies: vec![],
                    disclosure: OutboundContent::Reviewed(pin(&format!("review-{key}"), 1)),
                },
            )
            .unwrap()
            .object
            .unwrap();
        self.import_case(cases, &p)
    }
}

#[test]
fn human_idea_requires_authentic_review_and_keeps_credit_through_validation_and_paraphrases() {
    let (mut f, mut cases) = setup();
    let mut idea = contribution("human-idea", "a", OriginKind::HumanIdea, vec![]);
    if let CaseArtifact::Contribution(c) = &mut idea.artifact {
        c.attribution = Attribution::Known(BTreeSet::from([human("a")]));
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "unreviewed", &idea),
        Err(Error::Denied)
    );
    f.publish_human_contribution(&mut cases, "idea", &idea, HumanInteractionKind::Idea)
        .unwrap();
    for (id, who, origin) in [
        ("engineering-validation", "b", OriginKind::Validation),
        ("paraphrase", "c", OriginKind::Synthesis),
    ] {
        f.publish_governed(
            &mut cases,
            who,
            id,
            &contribution(id, who, origin, vec![pin("human-idea", 1)]),
        )
        .unwrap();
    }
    let mut interpreted = meaning(
        "interpreted-idea",
        Disagreement::Terminology,
        BTreeMap::new(),
        "Incremental aggregation in engineering terms",
    );
    if let CaseArtifact::Interpretation(i) = &mut interpreted.artifact {
        i.contribution = pin("human-idea", 1);
    }
    f.publish_governed(&mut cases, "a", "interpret-human", &interpreted)
        .unwrap();
    f.publish_governed(
        &mut cases,
        "b",
        "indirect-summary",
        &contribution(
            "indirect-summary",
            "b",
            OriginKind::Synthesis,
            vec![pin("interpreted-idea", 1)],
        ),
    )
    .unwrap();
    let families = f
        .case_access("d", |a| {
            cases.contribution_families(
                &a,
                &[
                    pin("engineering-validation", 1),
                    pin("paraphrase", 1),
                    pin("indirect-summary", 1),
                ],
            )
        })
        .unwrap();
    assert_eq!(families.len(), 1);
    assert_eq!(families[0].roots, BTreeSet::from([pin("human-idea", 1)]));
    assert_eq!(families[0].contributions.len(), 4);
    assert!(
        families[0]
            .contributions
            .iter()
            .any(|c| c.attribution == Attribution::Known(BTreeSet::from([human("a")])))
    );
    let json = serde_json::to_string(&families).unwrap();
    assert!(!json.contains("PRIVATE SENTINEL"));
    assert!(!json.contains("private-idea"));
    let indirect = f
        .case_access("d", |a| {
            cases.contribution_families(&a, &[pin("indirect-summary", 1)])
        })
        .unwrap();
    assert_eq!(indirect[0].contributions.len(), 2);
    assert!(
        indirect[0]
            .contributions
            .iter()
            .any(|c| c.pin == pin("human-idea", 1))
    );
    let mut forged = contribution(
        "agent-idea",
        "b",
        OriginKind::AgentSuggestion,
        vec![pin("human-idea", 1)],
    );
    if let CaseArtifact::Contribution(c) = &mut forged.artifact {
        c.attribution = Attribution::Known(BTreeSet::from([human("a")]));
    }
    assert_eq!(
        f.publish_governed(&mut cases, "b", "owning-is-not-authorship", &forged),
        Err(Error::Denied)
    );
}

#[test]
fn human_correction_preserves_original_and_invalidates_only_its_dependents() {
    let (mut f, mut cases) = setup();
    let mut idea = contribution("idea", "a", OriginKind::HumanIdea, vec![]);
    if let CaseArtifact::Contribution(c) = &mut idea.artifact {
        c.attribution = Attribution::Known(BTreeSet::from([human("a")]));
    }
    f.publish_human_contribution(&mut cases, "idea", &idea, HumanInteractionKind::Idea)
        .unwrap();
    f.publish_governed(
        &mut cases,
        "b",
        "synthesis",
        &contribution(
            "synthesis",
            "b",
            OriginKind::Synthesis,
            vec![pin("idea", 1)],
        ),
    )
    .unwrap();
    let mut correction = contribution("correction", "a", OriginKind::Correction, vec![]);
    if let CaseArtifact::Contribution(c) = &mut correction.artifact {
        c.correction_of = Some(pin("idea", 1));
        c.content = "Correction: use bounded incremental aggregation".into();
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "agent-cannot-retract-human", &correction),
        Err(Error::Denied)
    );
    if let CaseArtifact::Contribution(c) = &mut correction.artifact {
        c.attribution = Attribution::Known(BTreeSet::from([human("a")]));
    }
    f.publish_human_contribution(
        &mut cases,
        "correction",
        &correction,
        HumanInteractionKind::Correction,
    )
    .unwrap();
    assert_eq!(
        f.case_view(&cases, "b", &pin("idea", 1)).unwrap().document,
        idea
    );
    assert!(!f.case_view(&cases, "b", &pin("idea", 1)).unwrap().current);
    assert!(
        !f.case_view(&cases, "b", &pin("synthesis", 1))
            .unwrap()
            .current
    );
    assert!(
        f.case_view(&cases, "b", &pin("correction", 1))
            .unwrap()
            .current
    );
    assert!(f.case_view(&cases, "b", &pin("option", 1)).unwrap().current);
    let mut followup = contribution("followup-correction", "a", OriginKind::Correction, vec![]);
    if let CaseArtifact::Contribution(c) = &mut followup.artifact {
        c.correction_of = Some(pin("correction", 1));
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "indirect-retraction-denied", &followup),
        Err(Error::Denied)
    );
    let mut overwrite = idea;
    if let CaseArtifact::Contribution(c) = &mut overwrite.artifact {
        c.pin.version = Version(2);
    }
    assert_eq!(
        f.publish_governed(&mut cases, "a", "overwrite", &overwrite),
        Err(Error::Invalid)
    );
    let restored: CaseWorkspace =
        serde_json::from_str(&serde_json::to_string(&cases).unwrap()).unwrap();
    assert_eq!(restored, cases);
}

fn meaning(
    id: &str,
    disagreement: Disagreement,
    vocabulary: BTreeMap<String, String>,
    text: &str,
) -> CaseDocument {
    let mut p = provenance();
    p.audience = audience();
    CaseDocument {
        artifact: CaseArtifact::Interpretation(Interpretation {
            pin: pin(id, 1),
            contribution: pin("original", 1),
            meaning: text.into(),
            vocabulary,
            referents: vec![],
            units: vec![
                "freshness_max_ms=300000".into(),
                "ui_response_max_ms=200".into(),
            ],
            scope: vec!["option".into()],
            causal_assumptions: vec![],
            uncertainty: vec![],
            alternatives: vec![],
            disagreement: Some(disagreement),
            provenance: p,
        }),
        relationships: vec![],
    }
}

#[test]
fn professional_glosses_preserve_freshness_latency_cost_conflict_conditions_and_dissent() {
    let (mut f, mut cases) = setup();
    f.publish_governed(
        &mut cases,
        "a",
        "original",
        &contribution("original", "a", OriginKind::AgentSuggestion, vec![]),
    )
    .unwrap();
    let terminology = meaning(
        "terminology",
        Disagreement::Terminology,
        BTreeMap::from([
            (
                "engineering".into(),
                "Refresh data within 300000 ms; UI response is separately bounded to 200 ms".into(),
            ),
            (
                "sales".into(),
                "Promise data no older than five minutes".into(),
            ),
            (
                "marketing".into(),
                "Describe five-minute freshness, without an instantaneous-data claim".into(),
            ),
        ]),
        "Data freshness is distinct from interaction latency",
    );
    let conflict = meaning(
        "conflict",
        Disagreement::CompetingRequirements,
        BTreeMap::new(),
        "Subsecond freshness requires more capacity; the cost/speed conflict remains",
    );
    for (name, doc) in [("terminology", terminology), ("conflict", conflict)] {
        f.source(name, 1, serde_json::to_string(&doc).unwrap());
        let p = f
            .apply(
                "a",
                name,
                publish(
                    Version(1),
                    None,
                    ExchangeOperation::Interpret,
                    &["b", "c", "d"],
                    name,
                    vec![],
                ),
            )
            .unwrap()
            .object
            .unwrap();
        f.import_case(&mut cases, &p).unwrap();
    }
    let mut alternative = option("option", vec![pin("terminology", 1), pin("conflict", 1)]);
    if let CaseArtifact::Alternative(a) = &mut alternative.artifact {
        a.pin.version = Version(2);
        a.sacrifices =
            vec!["Cannot promise subsecond data freshness with the current capacity".into()];
    }
    f.publish_governed(&mut cases, "a", "option-v2", &alternative)
        .unwrap();
    let mut rec = recommendation(2);
    if let CaseArtifact::Recommendation(r) = &mut rec.artifact {
        r.alternatives = vec![pin("option", 2)];
        r.conditions.push(Condition {
            id: "capacity".into(),
            dependencies: vec![pin("conflict", 1)],
            resolution_criteria: "Fund additional capacity before promising subsecond freshness"
                .into(),
        });
    }
    f.publish_governed(&mut cases, "a", "recommendation-v2", &rec)
        .unwrap();
    let mut objection = assessment("d", 1, 2, AssessmentStatus::Objection);
    if let CaseArtifact::Assessment(a) = &mut objection.artifact {
        a.reasons = vec![
            "Customer still needs subsecond freshness; the requirement conflict is unresolved"
                .into(),
        ];
    }
    f.publish_governed(&mut cases, "d", "objection", &objection)
        .unwrap();
    let mut outputs = Vec::new();
    for (who, term, depth) in [
        ("a", "engineering", ExplanationDepth::Detailed),
        ("b", "sales", ExplanationDepth::Overview),
        ("c", "marketing", ExplanationDepth::Overview),
    ] {
        outputs.push(
            f.case_access(who, |a| {
                cases.explain(
                    &a,
                    &pin("recommendation", 2),
                    ExplanationRequest {
                        depth,
                        terms: BTreeSet::from([term.into()]),
                        explore: vec![],
                    },
                )
            })
            .unwrap(),
        );
    }
    assert_eq!(outputs[0].core, outputs[1].core);
    assert_eq!(outputs[1].core, outputs[2].core);
    assert!(!outputs[0].detail.is_empty());
    assert!(outputs[1].detail.is_empty());
    assert!(
        outputs[0].glossary["engineering"][0]
            .meaning
            .contains("300000 ms")
    );
    assert!(
        outputs[1].glossary["sales"][0]
            .meaning
            .contains("five minutes")
    );
    assert!(
        outputs[2].glossary["marketing"][0]
            .meaning
            .contains("without an instantaneous")
    );
    assert_eq!(outputs[0].core.consensus.status, ConsensusStatus::Blocked);
    assert_eq!(outputs[0].core.recommendation.conditions.len(), 1);
    assert_eq!(
        outputs[0].core.assessments[0].reasons,
        vec!["Customer still needs subsecond freshness; the requirement conflict is unresolved"]
    );
    assert!(
        outputs[0]
            .core
            .interpretations
            .iter()
            .any(|i| i.disagreement == Some(Disagreement::CompetingRequirements))
    );
}

#[test]
fn exploration_respects_permissions_and_joint_disputed_unknown_credit_remain_explicit() {
    let (mut f, mut cases) = setup();
    for who in ["a", "b"] {
        f.publish_governed(
            &mut cases,
            who,
            &format!("idea-{who}"),
            &contribution(
                &format!("idea-{who}"),
                who,
                OriginKind::AgentSuggestion,
                vec![],
            ),
        )
        .unwrap();
    }
    let mut joint = contribution(
        "joint",
        "c",
        OriginKind::Synthesis,
        vec![pin("idea-a", 1), pin("idea-b", 1)],
    );
    if let CaseArtifact::Contribution(c) = &mut joint.artifact {
        c.attribution = Attribution::Joint(BTreeSet::from([actor("a"), actor("b"), actor("c")]));
    }
    f.publish_governed(&mut cases, "c", "joint", &joint)
        .unwrap();
    let explanation = f
        .case_access("d", |a| {
            cases.explain(
                &a,
                &pin("recommendation", 1),
                ExplanationRequest {
                    depth: ExplanationDepth::Overview,
                    terms: BTreeSet::new(),
                    explore: vec![pin("joint", 1)],
                },
            )
        })
        .unwrap();
    assert_eq!(explanation.explored[0].document, joint);
    let mut disputed = contribution(
        "disputed",
        "d",
        OriginKind::Synthesis,
        vec![pin("idea-a", 1), pin("idea-b", 1)],
    );
    if let CaseArtifact::Contribution(c) = &mut disputed.artifact {
        c.attribution = Attribution::Disputed(vec![pin("idea-a", 1), pin("idea-b", 1)]);
    }
    f.publish_governed(&mut cases, "d", "disputed", &disputed)
        .unwrap();
    let mut unknown = contribution("unknown", "a", OriginKind::AgentSuggestion, vec![]);
    if let CaseArtifact::Contribution(c) = &mut unknown.artifact {
        c.attribution = Attribution::Unknown;
        c.audience.principals = BTreeSet::from(["a".into(), "b".into()]);
    }
    let p = f.publish_case("unknown", &unknown, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert_eq!(
        f.case_access("c", |a| cases.explain(
            &a,
            &pin("recommendation", 1),
            ExplanationRequest {
                depth: ExplanationDepth::Overview,
                terms: BTreeSet::new(),
                explore: vec![pin("unknown", 1)]
            }
        )),
        Err(Error::Denied)
    );
    assert_eq!(
        f.case_view(&cases, "b", &pin("unknown", 1))
            .unwrap()
            .document,
        unknown
    );
}
