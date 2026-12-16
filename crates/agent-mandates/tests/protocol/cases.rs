use super::*;

#[path = "cases/governance.rs"]
mod governance;

fn provenance() -> Provenance {
    Provenance {
        source: None,
        author: actor("a"),
        recorded_at: time(1),
        observed_at: None,
        fresh_until: None,
        audience: Audience {
            principals: BTreeSet::from(["a".into(), "b".into()]),
            purpose: "exchange".into(),
            policy: pin("policy", 1),
        },
    }
}
fn evidence(id: &str, version: u64) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Evidence(Evidence {
            pin: pin(id, version),
            kind: EvidenceKind::Assertion,
            claim: "Customer hopes for this date".into(),
            provenance: provenance(),
            dependencies: vec![],
            uncertainty: Some("Not a contractual deadline".into()),
        }),
        relationships: vec![],
    }
}
fn option(id: &str, deps: Vec<Pin>) -> CaseDocument {
    CaseDocument {
        artifact: CaseArtifact::Alternative(Alternative {
            pin: pin(id, 1),
            title: "Deliver feature".into(),
            resources: vec![],
            outcomes: vec![],
            sacrifices: vec!["Postpone other feature".into()],
            assumptions: deps,
            constraints: vec![],
            unknowns: vec![],
        }),
        relationships: vec![],
    }
}
impl Fixture {
    fn publish_case(&mut self, source: &str, doc: &CaseDocument, recipients: &[&str]) -> Pin {
        self.source(source, 1, serde_json::to_string(doc).unwrap());
        let op = match &doc.artifact {
            CaseArtifact::Evidence(_) => ExchangeOperation::Contribute,
            CaseArtifact::Interpretation(_) | CaseArtifact::Constraint(_) => {
                ExchangeOperation::Interpret
            }
            CaseArtifact::Alternative(_) => ExchangeOperation::Propose,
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
        self.apply(
            "a",
            source,
            publish(Version(1), None, op, recipients, source, vec![]),
        )
        .unwrap()
        .object
        .unwrap()
    }
    fn case_access<T>(&self, reader: &str, f: impl FnOnce(CaseAccess<'_, '_>) -> T) -> T {
        f(CaseAccess {
            verification: None,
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
    fn import_case(&self, cases: &mut CaseWorkspace, publication: &Pin) -> Result<Pin, Error> {
        self.case_access("a", |a| cases.import(&a, &"session".into(), publication))
    }
    fn case_view(
        &self,
        cases: &CaseWorkspace,
        reader: &str,
        pin: &Pin,
    ) -> Result<CaseArtifactView, Error> {
        self.case_access(reader, |a| cases.view(&a, pin))
    }
}

#[test]
fn typed_case_import_retries_restart_and_selective_correction() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let source = f.publish_case("deadline-source", &evidence("deadline", 1), &["b"]);
    assert_eq!(
        f.import_case(&mut cases, &source).unwrap(),
        pin("deadline", 1)
    );
    let before = cases.clone();
    f.import_case(&mut cases, &source).unwrap();
    assert_eq!(cases, before);
    let alternative = f.publish_case(
        "option-source",
        &option("option", vec![pin("deadline", 1)]),
        &["b"],
    );
    f.import_case(&mut cases, &alternative).unwrap();
    let unrelated = f.publish_case("other-source", &option("other", vec![]), &["b"]);
    f.import_case(&mut cases, &unrelated).unwrap();
    let view = f.case_view(&cases, "b", &pin("option", 1)).unwrap();
    assert!(view.current);
    assert!(view.unresolved.contains("Not a contractual deadline"));
    let correction = f.publish_case("corrected-source", &evidence("deadline", 2), &["b"]);
    f.import_case(&mut cases, &correction).unwrap();
    assert!(!f.case_view(&cases, "b", &pin("option", 1)).unwrap().current);
    assert!(f.case_view(&cases, "b", &pin("other", 1)).unwrap().current);
    let restored: CaseWorkspace =
        serde_json::from_str(&serde_json::to_string(&cases).unwrap()).unwrap();
    assert_eq!(restored, cases);
    assert!(!format!("{cases:?}").contains("Customer"));
}

#[test]
fn case_data_cannot_forge_authority_authorship_or_audience() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let mut doc = evidence("fake", 1);
    if let CaseArtifact::Evidence(v) = &mut doc.artifact {
        v.kind = EvidenceKind::Authority;
    }
    let p = f.publish_case("fake-authority", &doc, &["b"]);
    assert_eq!(f.import_case(&mut cases, &p), Err(Error::Denied));
    if let CaseArtifact::Evidence(v) = &mut doc.artifact {
        v.kind = EvidenceKind::Assertion;
        v.provenance.author = human("b");
    }
    let p = f.publish_case("fake-author", &doc, &["b"]);
    assert_eq!(f.import_case(&mut cases, &p), Err(Error::Denied));
    let p = f.publish_case("real", &evidence("real", 1), &["b"]);
    assert_eq!(
        f.case_access("b", |a| cases.import(&a, &"session".into(), &p)),
        Err(Error::Denied)
    );
    f.import_case(&mut cases, &p).unwrap();
    assert_eq!(
        f.case_view(&cases, "c", &pin("real", 1)),
        Err(Error::Denied)
    );
    let derived = f.publish_case(
        "broadened",
        &option("broadened", vec![pin("real", 1)]),
        &["b", "c"],
    );
    let before = cases.clone();
    assert_eq!(f.import_case(&mut cases, &derived), Err(Error::Denied));
    assert_eq!(cases, before);
}

#[test]
fn publication_source_and_roster_are_rechecked_at_view_time() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let p = f.publish_case("original", &evidence("evidence", 1), &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let o = f.publish_case(
        "option",
        &option("option", vec![pin("evidence", 1)]),
        &["b"],
    );
    f.import_case(&mut cases, &o).unwrap();
    f.admin(
        "a",
        "roster",
        HostExchangeCommand::Membership {
            expected_roster: Version(1),
            participants: members(&["a", "b", "c"]),
        },
    )
    .unwrap();
    assert!(!f.case_view(&cases, "b", &pin("option", 1)).unwrap().current);
    f.source(
        "original",
        2,
        "Source corrected; old text must not escape through a case copy".into(),
    );
    assert_eq!(
        f.case_view(&cases, "b", &pin("option", 1)),
        Err(Error::Denied)
    );
}

#[test]
fn constraints_keep_interpretation_and_unknown_adjustability() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let p = f.publish_case("claim", &evidence("claim", 1), &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let interpretation = CaseDocument {
        artifact: CaseArtifact::Interpretation(Interpretation {
            pin: pin("meaning", 1),
            contribution: pin("claim", 1),
            meaning: "Target may be adjustable".into(),
            vocabulary: BTreeMap::new(),
            referents: vec![],
            units: vec![],
            scope: vec!["option".into()],
            causal_assumptions: vec![],
            uncertainty: vec![],
            alternatives: vec![],
            disagreement: None,
            provenance: provenance(),
        }),
        relationships: vec![],
    };
    let p = f.publish_case("interpretation", &interpretation, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let constraint = CaseDocument {
        artifact: CaseArtifact::Constraint(BusinessConstraint {
            pin: pin("constraint", 1),
            source: pin("claim", 1),
            interpretation: pin("meaning", 1),
            scope: vec!["option".into()],
            adjustability: Adjustability::Unknown,
            controlling_authority: Some("a".into()),
        }),
        relationships: vec![],
    };
    let p = f.publish_case("constraint", &constraint, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let mut doc = option("option", vec![]);
    if let CaseArtifact::Alternative(v) = &mut doc.artifact {
        v.constraints.push(pin("constraint", 1));
    }
    let p = f.publish_case("option", &doc, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert!(
        f.case_view(&cases, "b", &pin("option", 1))
            .unwrap()
            .unresolved
            .contains("Constraint adjustability is unknown")
    );
    assert_eq!(
        f.case_view(&cases, "b", &pin("constraint", 1))
            .unwrap()
            .document,
        constraint
    );
}

#[test]
fn capacity_projection_requires_current_options_and_resource_scope() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let p = f.publish_case("evidence", &evidence("claim", 1), &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let mut doc = option("option", vec![pin("claim", 1)]);
    if let CaseArtifact::Alternative(v) = &mut doc.artifact {
        v.resources.push(ResourceUse {
            resource: "shared".into(),
            amount: Some(Quantity {
                minimum: 2,
                maximum: 4,
                unit: "slots".into(),
            }),
            window: TimeWindow {
                start: time(2),
                end: time(5),
            },
            reservation: None,
        });
    }
    let p = f.publish_case("option", &doc, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    let projected = f
        .case_access("b", |a| cases.capacity_options(&a, &[pin("option", 1)]))
        .unwrap();
    assert_eq!(projected[0].principal, PrincipalRef::from("a"));
    assert_eq!(
        projected[0].resources[0].amount.as_ref().unwrap().maximum,
        4
    );
    let mut private = option("private-option", vec![]);
    if let CaseArtifact::Alternative(v) = &mut private.artifact {
        v.resources = projected[0].resources.clone();
        v.resources[0].resource = "private-a".into();
    }
    let p = f.publish_case("private-option", &private, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert_eq!(
        f.case_access("b", |a| cases
            .capacity_options(&a, &[pin("private-option", 1)])),
        Err(Error::Denied)
    );
    let p = f.publish_case("changed", &evidence("claim", 2), &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert_eq!(
        f.case_access("b", |a| cases.capacity_options(&a, &[pin("option", 1)])),
        Err(Error::Stale)
    );
}

#[test]
fn expired_and_wrong_case_documents_cannot_be_admitted() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let mut doc = evidence("expired", 1);
    if let CaseArtifact::Evidence(v) = &mut doc.artifact {
        v.provenance.fresh_until = Some(time(1));
    }
    let p = f.publish_case("expired", &doc, &["b"]);
    assert_eq!(f.import_case(&mut cases, &p), Err(Error::Stale));
    let p = f.publish_case("other", &evidence("other", 1), &["b"]);
    let mut other = CaseWorkspace::new(pin("another-case", 1), 32);
    assert_eq!(f.import_case(&mut other, &p), Err(Error::Denied));
}

#[test]
fn case_revision_limit_and_implicit_uncertainty_survive_import() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 1);
    let mut doc = evidence("hypothesis", 1);
    if let CaseArtifact::Evidence(v) = &mut doc.artifact {
        v.kind = EvidenceKind::Hypothesis;
        v.uncertainty = None;
    }
    let p = f.publish_case("hypothesis", &doc, &["b"]);
    f.import_case(&mut cases, &p).unwrap();
    assert!(
        f.case_view(&cases, "b", &pin("hypothesis", 1))
            .unwrap()
            .unresolved
            .contains("Hypothesis requires validation")
    );
    let p = f.publish_case("too-many", &evidence("second", 1), &["b"]);
    let before = cases.clone();
    assert_eq!(f.import_case(&mut cases, &p), Err(Error::Limit));
    assert_eq!(cases, before);
}

#[test]
fn exact_case_reads_match_visible_publications_and_recheck_version_audience_and_context() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    f.source("context", 1, "Permitted context for the publication".into());
    f.source(
        "selected-source",
        1,
        serde_json::to_string(&evidence("selected", 1)).unwrap(),
    );
    let first = f
        .apply(
            "a",
            "selected",
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["b"],
                "selected-source",
                vec![pin("context", 1)],
            ),
        )
        .unwrap()
        .object
        .unwrap();
    f.import_case(&mut cases, &first).unwrap();
    let unrelated = f.publish_case("unrelated-source", &evidence("unrelated", 1), &["b"]);
    f.import_case(&mut cases, &unrelated).unwrap();
    assert_eq!(
        f.case_view(&cases, "c", &pin("selected", 1)),
        Err(Error::Denied)
    );
    let visible = f
        .view("b")
        .objects
        .into_iter()
        .find(|p| p.pin == first)
        .unwrap();
    assert_eq!(
        f.case_view(&cases, "b", &pin("selected", 1))
            .unwrap()
            .document,
        serde_json::from_str::<CaseDocument>(&visible.text).unwrap()
    );
    // An unavailable unrelated source cannot suppress the requested publication.
    f.source("unrelated-source", 2, "Corrected unrelated source".into());
    assert!(
        f.case_view(&cases, "b", &pin("selected", 1))
            .unwrap()
            .current
    );
    assert!(f.view("b").objects.iter().all(|p| p.pin != unrelated));
    // A superseded exchange version must not become an alternate read route,
    // even while its original source is still available.
    let corrected = evidence("selected", 2);
    f.source(
        "corrected-source",
        1,
        serde_json::to_string(&corrected).unwrap(),
    );
    let second = f
        .apply(
            "a",
            "corrected",
            publish(
                Version(1),
                Some(first.clone()),
                ExchangeOperation::Contribute,
                &["b"],
                "corrected-source",
                vec![pin("context", 1)],
            ),
        )
        .unwrap()
        .object
        .unwrap();
    assert_eq!(
        f.case_view(&cases, "b", &pin("selected", 1)),
        Err(Error::Denied)
    );
    assert_eq!(f.import_case(&mut cases, &first), Err(Error::Denied));
    f.import_case(&mut cases, &second).unwrap();
    assert_eq!(
        f.case_view(&cases, "b", &pin("selected", 2))
            .unwrap()
            .document,
        corrected
    );
    assert_eq!(
        f.case_view(&cases, "c", &pin("selected", 2)),
        Err(Error::Denied)
    );
    f.source(
        "context",
        2,
        "Context changed after both successful reads".into(),
    );
    assert!(f.view("b").objects.iter().all(|p| p.pin != second));
    assert_eq!(
        f.case_view(&cases, "b", &pin("selected", 2)),
        Err(Error::Denied)
    );
}

#[test]
fn exact_case_reads_do_not_retain_authority_or_erased_source_access() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 32);
    let publication = f.publish_case("source", &evidence("claim", 1), &["b"]);
    f.import_case(&mut cases, &publication).unwrap();
    assert!(f.case_view(&cases, "b", &pin("claim", 1)).is_ok());
    f.auth.fresh = false;
    assert!(f.case_view(&cases, "b", &pin("claim", 1)).is_err());
    f.auth.fresh = true;
    assert!(f.case_view(&cases, "b", &pin("claim", 1)).is_ok());
    f.with(|_, info, gate| info.erase_source(gate, &human("a"), "erase-source", pin("source", 1)))
        .unwrap();
    assert!(f.view("b").objects.is_empty());
    assert_eq!(
        f.case_view(&cases, "b", &pin("claim", 1)),
        Err(Error::Denied)
    );
}

#[test]
fn unconfigured_case_clock_persists_and_only_advances_on_successful_import() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let mut cases = CaseWorkspace::new(pin("case", 1), 8);
    let first = f.publish_case("first-source", &evidence("first", 1), &["b"]);
    let second = f.publish_case("second-source", &evidence("second", 1), &["b"]);
    f.now = time(10);
    let first_pin = f.import_case(&mut cases, &first).unwrap();
    let mut restored: CaseWorkspace =
        serde_json::from_slice(&serde_json::to_vec(&cases).unwrap()).unwrap();
    f.now = time(9);
    assert_eq!(f.case_view(&restored, "a", &first_pin), Err(Error::Clock));
    assert_eq!(f.import_case(&mut restored, &second), Err(Error::Clock));
    f.now = time(20);
    assert!(f.import_case(&mut restored, &pin("missing", 1)).is_err());
    assert_eq!(restored, cases);
    f.now = time(10);
    f.import_case(&mut restored, &second).unwrap();
}
