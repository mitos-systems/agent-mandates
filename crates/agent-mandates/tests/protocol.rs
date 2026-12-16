use agent_mandates::*;
use std::collections::{BTreeMap, BTreeSet};

#[path = "protocol/cases.rs"]
mod cases;

fn pin(id: &str, v: u64) -> Pin {
    Pin {
        id: id.into(),
        version: Version(v),
    }
}
fn time(value: u64) -> TimePoint {
    TimePoint {
        domain: "ticks".into(),
        value,
    }
}
fn actor(id: &str) -> CallerId {
    CallerId(format!("agent-{id}"))
}
fn human(id: &str) -> CallerId {
    CallerId(format!("human-{id}"))
}
fn members(ids: &[&str]) -> BTreeSet<RepresentativeId> {
    ids.iter().map(|s| (*s).into()).collect()
}

struct Fixture {
    registry: Registry,
    info: InformationSpace,
    book: ExchangeBook,
    auth: AuthoritySnapshot,
    now: TimePoint,
}
impl Fixture {
    fn new(profile: ExchangeProfile) -> Self {
        Self::limited(profile, 64, 5, 64)
    }

    fn limited(
        profile: ExchangeProfile,
        max_messages: u64,
        max_queries: u64,
        queued: usize,
    ) -> Self {
        Self::configured(profile, max_messages, max_queries, queued, "case", 8192)
    }

    fn configured(
        profile: ExchangeProfile,
        max_messages: u64,
        max_queries: u64,
        queued: usize,
        case_id: &str,
        session_context_bytes: usize,
    ) -> Self {
        let principals: BTreeSet<PrincipalRef> =
            ["a", "b", "c", "d"].into_iter().map(Into::into).collect();
        let auth = AuthoritySnapshot {
            fresh: true,
            principals: principals
                .iter()
                .map(|p| {
                    (
                        p.clone(),
                        IssuanceAuthority {
                            version: Version(1),
                            issuers: BTreeSet::from([human(&p.0)]),
                        },
                    )
                })
                .collect(),
        };
        let mut registry = Registry::new(
            time(0),
            Limits {
                active_instances: 8,
                active_per_principal: 2,
                retained_instances: 16,
                command_receipts: 128,
                delegation_depth: 1,
                context_refs: 16,
                text_bytes: 4096,
                scope_entries: 32,
            },
            principals.iter().map(|p| (p.clone(), 100)).collect(),
        );
        for id in ["a", "b", "c", "d"] {
            let mandate = ExecutionMandate {
                id: MandateId(format!("mandate-{id}")),
                version: Version(1),
                issuer: human(id),
                principal: id.into(),
                representative: id.into(),
                objective: "Independent representation".into(),
                scope: Scope {
                    operations: BTreeSet::from([
                        Operation::Invite,
                        Operation::Join,
                        Operation::Read,
                        Operation::Disclose,
                        Operation::Inquire,
                        Operation::Propose,
                        Operation::Accept,
                        Operation::Reject,
                        Operation::Withdraw,
                        Operation::RequestAuthority,
                        Operation::Contribute,
                        Operation::Interpret,
                        Operation::Correct,
                        Operation::Challenge,
                        Operation::Assess,
                        Operation::Investigate,
                    ]),
                    resources: BTreeSet::from([
                        "shared".into(),
                        ResourceRef(format!("private-{id}")),
                    ]),
                    recipients: principals.clone(),
                    purposes: BTreeSet::from(["exchange".into()]),
                },
                constraints: AuthorityConstraints {
                    not_before: 0,
                    amount_ceilings: BTreeMap::new(),
                    approval_required: BTreeSet::new(),
                },
                expires_at: time(100),
                parent: None,
                issuance_version: Version(1),
                delegation_depth: 0,
                budget: 50,
            };
            registry
                .apply(
                    &human(id),
                    &auth,
                    &time(1),
                    "spawn",
                    Command::Spawn {
                        actor: actor(id),
                        mandate: Box::new(mandate),
                    },
                )
                .unwrap();
            registry
                .apply(
                    &human(id),
                    &auth,
                    &time(1),
                    "activate",
                    Command::Transition {
                        id: id.into(),
                        expected: Version(1),
                        to: Lifecycle::Active,
                    },
                )
                .unwrap();
        }
        let info = InformationSpace::new(
            time(0),
            InformationLimits {
                sources: 64,
                versions_per_source: 8,
                policies: 16,
                context_sources: 16,
                context_bytes: 8192,
                text_bytes: 4096,
                selector_entries: 32,
                receipts: 512,
                subscriptions: 64,
                messages: 128,
                mailbox_pending: 64,
                reviews: 64,
            },
        );
        let book = ExchangeBook::new(
            time(0),
            ExchangeLimits {
                sessions: 8,
                receipts: 256,
                participants: 8,
                objects: 64,
                text_bytes: 4096,
                dependencies: 16,
            },
        );
        let mut f = Self {
            registry,
            info,
            book,
            auth,
            now: time(1),
        };
        f.with(|_, i, g| {
            i.put_policy(
                g,
                &human("a"),
                "policy",
                InformationPolicy {
                    pin: pin("policy", 1),
                    owner: "a".into(),
                    readers: Readers::Principals(principals.clone()),
                    purposes: BTreeSet::from(["exchange".into()]),
                    disclose_to: principals,
                },
            )
        })
        .unwrap();
        let participants = if profile == ExchangeProfile::Bilateral {
            members(&["a", "b"])
        } else {
            members(&["a", "b", "c", "d"])
        };
        let open = OpenExchange {
            id: "session".into(),
            case: pin(case_id, 1),
            owner: "a".into(),
            creator: "a".into(),
            participants: participants.clone(),
            profile,
            resource: "shared".into(),
            purpose: "exchange".into(),
            policy: pin("policy", 1),
            expires_at: time(50),
            limits: SessionLimits {
                messages: max_messages,
                spend: 50,
                query_count: max_queries,
                queued,
                context_bytes: session_context_bytes,
                retries: 2,
                backoff: 1,
                no_progress: 5,
            },
        };
        f.with(|b, i, g| b.open(i, g, &human("a"), "open", open))
            .unwrap();
        for id in participants.iter().filter(|r| r.0 != "a") {
            let expected = f.view("a").session.version;
            f.apply(&id.0, "join", ExchangeCommand::Join { expected })
                .unwrap();
        }
        f
    }
    fn with<T>(
        &mut self,
        f: impl FnOnce(&mut ExchangeBook, &mut InformationSpace, &InformationGate<'_>) -> T,
    ) -> T {
        f(
            &mut self.book,
            &mut self.info,
            &InformationGate {
                registry: &self.registry,
                authority: &self.auth,
                now: &self.now,
            },
        )
    }
    fn view(&mut self, id: &str) -> ExchangeProjection {
        self.with(|b, i, g| b.project(i, g, &actor(id), &"session".into(), &id.into()))
            .unwrap()
    }
    fn request(&self, id: &str, command: ExchangeCommand) -> ExchangeRequest {
        let m = &self.registry.representative(&id.into()).unwrap().mandate;
        ExchangeRequest {
            session: "session".into(),
            representative: id.into(),
            mandate: MandateBinding {
                id: m.id.clone(),
                version: m.version,
            },
            command,
        }
    }
    fn apply(
        &mut self,
        id: &str,
        key: &str,
        command: ExchangeCommand,
    ) -> Result<ExchangeReceipt, Error> {
        let request = self.request(id, command);
        self.with(|b, i, g| b.apply(i, g, &actor(id), key, request))
    }
    fn source(&mut self, id: &str, v: u64, text: String) {
        self.with(|_, i, g| {
            i.put_source(
                g,
                &human("a"),
                &format!("{id}-{v}"),
                SourceWrite {
                    pin: pin(id, v),
                    resource: "shared".into(),
                    policy: "policy".into(),
                    text,
                    dependencies: vec![],
                    kind: EvidenceKind::Assertion,
                },
            )
        })
        .unwrap();
    }
    fn propose(&mut self, id: &str, key: &str, price: i64, counter: bool) -> ExchangeReceipt {
        let terms = terms(price);
        self.source(key, 1, serde_json::to_string(&terms).unwrap());
        let expected = self.view(id).session.version;
        self.apply(
            id,
            key,
            ExchangeCommand::Propose {
                expected,
                counter,
                terms,
                expires_at: time(40),
                dependencies: vec![],
                disclosure: OutboundContent::Source(pin(key, 1)),
            },
        )
        .unwrap()
    }
    fn accept(&mut self, id: &str, key: &str, proposal: Pin) -> Result<ExchangeReceipt, Error> {
        let expected = self.view(id).session.version;
        self.apply(id, key, ExchangeCommand::Accept { expected, proposal })
    }
    fn admin(
        &mut self,
        id: &str,
        key: &str,
        command: HostExchangeCommand,
    ) -> Result<ExchangeReceipt, Error> {
        self.with(|b, i, g| b.administer(i, g, &human(id), key, &"session".into(), command))
    }
    fn revise(&mut self, id: &str, mutate: impl FnOnce(&mut ExecutionMandate)) {
        let r = self.registry.representative(&id.into()).unwrap();
        let mut mandate = r.mandate.clone();
        mandate.version = Version(mandate.version.0 + 1);
        mutate(&mut mandate);
        self.registry
            .apply(
                &human(id),
                &self.auth,
                &self.now,
                "revise",
                Command::Revise {
                    id: id.into(),
                    expected: r.version,
                    mandate: Box::new(mandate),
                },
            )
            .unwrap();
    }
}
fn terms(price: i64) -> OfferTerms {
    OfferTerms {
        schema: pin("terms-schema", 1),
        terms: BTreeMap::from([("price".into(), TermValue::Integer(price))]),
        commitment_class: "exploratory".into(),
        commitments: BTreeMap::new(),
    }
}

#[test]
fn bilateral_counterproposal_exact_agreement_and_retry_survive_restart() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let first = f.propose("a", "offer", 100, false).object.unwrap();
    f.accept("a", "accept-old", first.clone()).unwrap();
    let second = f.propose("b", "counter", 90, true).object.unwrap();
    assert_ne!(first, second);
    assert_eq!(f.accept("a", "stale", first), Err(Error::Stale));
    f.accept("a", "accept-new", second.clone()).unwrap();
    let expected = f.view("b").session.version;
    let request = f.request(
        "b",
        ExchangeCommand::Accept {
            expected,
            proposal: second.clone(),
        },
    );
    let receipt = f
        .with(|b, i, g| b.apply(i, g, &actor("b"), "final", request.clone()))
        .unwrap();
    assert!(receipt.agreement.is_some());
    assert_eq!(f.view("a").state, SessionState::Agreed);
    f.book = serde_json::from_str(&serde_json::to_string(&f.book).unwrap()).unwrap();
    f.info = serde_json::from_str(&serde_json::to_string(&f.info).unwrap()).unwrap();
    let before = (f.book.clone(), f.info.clone());
    assert_eq!(
        f.with(|b, i, g| b.apply(i, g, &actor("b"), "final", request)),
        Ok(receipt)
    );
    assert_eq!((f.book.clone(), f.info.clone()), before);
    let agreement = f
        .with(|b, i, g| b.current_agreement(i, g, &actor("a"), &"session".into(), &"a".into()))
        .unwrap();
    assert_eq!(agreement.proposal, second);
    assert_eq!(agreement.participants.len(), 2);
    // Exact agreement remains distinct from permission to commit or dispatch.
    assert_eq!(
        f.registry.authorize(
            &actor("a"),
            &f.auth,
            &f.now,
            &"a".into(),
            &AccessRequest {
                operation: Operation::Commit,
                resources: BTreeSet::from(["shared".into()]),
                recipients: BTreeSet::new(),
                purpose: "exchange".into(),
                amounts: BTreeMap::new()
            }
        ),
        Err(Error::Denied)
    );
}

#[test]
fn racing_counterproposals_and_forged_terms_leave_both_stores_unchanged() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    f.propose("a", "first", 100, false);
    let expected = f.view("a").session.version;
    for (id, price) in [("left", 90), ("right", 80)] {
        f.source(id, 1, serde_json::to_string(&terms(price)).unwrap());
    }
    let make = |price, id: &str| ExchangeCommand::Propose {
        expected,
        counter: true,
        terms: terms(price),
        expires_at: time(40),
        dependencies: vec![],
        disclosure: OutboundContent::Source(pin(id, 1)),
    };
    f.apply("a", "left", make(90, "left")).unwrap();
    let before = (f.book.clone(), f.info.clone());
    assert_eq!(f.apply("b", "right", make(80, "right")), Err(Error::Stale));
    assert_eq!((f.book.clone(), f.info.clone()), before);
    let expected = f.view("b").session.version;
    assert_eq!(
        f.apply(
            "b",
            "forgery",
            ExchangeCommand::Propose {
                expected,
                counter: true,
                terms: terms(1),
                expires_at: time(40),
                dependencies: vec![],
                disclosure: OutboundContent::Source(pin("right", 1))
            }
        ),
        Err(Error::Denied)
    );
    assert_eq!((f.book.clone(), f.info.clone()), before);
}

#[test]
fn accepted_authority_revision_or_evidence_change_blocks_later_settlement() {
    for evidence in [false, true] {
        let mut f = Fixture::new(ExchangeProfile::Bilateral);
        let proposal = f.propose("a", "offer", 100, false).object.unwrap();
        f.accept("b", "b-accept", proposal.clone()).unwrap();
        if evidence {
            f.source("offer", 2, serde_json::to_string(&terms(101)).unwrap());
        } else {
            f.revise("b", |_| {});
        }
        let before = (f.book.clone(), f.info.clone());
        assert!(f.accept("a", "late", proposal).is_err());
        assert_eq!((f.book.clone(), f.info.clone()), before);
        assert!(f.view("a").holds.contains(&Hold::StaleInput));
        assert!(f.view("a").agreement.is_none());
    }
}

#[test]
fn historical_agreement_is_retained_but_revocation_blocks_commitment_use() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let proposal = f.propose("a", "offer", 100, false).object.unwrap();
    f.accept("a", "accept-a", proposal.clone()).unwrap();
    f.accept("b", "accept-b", proposal).unwrap();
    let agreement = f.view("a").agreement;
    let expected = f.registry.representative(&"b".into()).unwrap().version;
    f.registry
        .apply(
            &human("b"),
            &f.auth,
            &f.now,
            "revoke",
            Command::Transition {
                id: "b".into(),
                expected,
                to: Lifecycle::Revoked,
            },
        )
        .unwrap();
    let view = f.view("a");
    assert_eq!(view.agreement, agreement);
    assert!(view.offer.is_none());
    assert!(view.holds.contains(&Hold::StaleInput));
    assert!(
        f.with(|b, i, g| b.current_agreement(i, g, &actor("a"), &"session".into(), &"a".into()))
            .is_err()
    );
}

#[test]
fn reject_leaves_session_active_and_withdraw_closes_without_agreement() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let proposal = f.propose("a", "offer", 100, false).object.unwrap();
    let expected = f.view("b").session.version;
    f.apply(
        "b",
        "reject",
        ExchangeCommand::Reject { expected, proposal },
    )
    .unwrap();
    assert_eq!(f.view("a").state, SessionState::Active);
    assert!(f.view("a").offer.is_none());
    f.propose("a", "new-offer", 95, false);
    let expected = f.view("b").session.version;
    f.apply("b", "withdraw", ExchangeCommand::Withdraw { expected })
        .unwrap();
    assert_eq!(f.view("a").state, SessionState::Closed);
    assert!(f.view("a").agreement.is_none());
}

#[test]
fn authority_wait_is_private_durable_and_stale_human_answers_do_not_grant_it() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let proposal = f.propose("a", "offer", 100, false).object.unwrap();
    let expected = f.view("b").session.version;
    let receipt = f
        .apply(
            "b",
            "request",
            ExchangeCommand::RequestAuthority {
                expected,
                proposal: Some(proposal.clone()),
                needed: Operation::Commit,
            },
        )
        .unwrap();
    assert!(f.view("a").pending_authority.is_empty());
    assert_eq!(f.view("b").pending_authority.len(), 1);
    assert!(f.view("a").holds.contains(&Hold::Authority));
    f.book = serde_json::from_str(&serde_json::to_string(&f.book).unwrap()).unwrap();
    let pending = f.view("b").pending_authority[0].clone();
    let resolve = HostExchangeCommand::ResolveAuthority {
        request: receipt.object.unwrap(),
        mandate: pending.mandate,
        resume: true,
    };
    assert_eq!(f.admin("a", "foreign", resolve.clone()), Err(Error::Denied));
    assert_eq!(
        f.admin("b", "not-granted", resolve.clone()),
        Err(Error::Denied)
    );
    f.revise("b", |m| {
        m.scope.operations.insert(Operation::Commit);
    });
    assert_eq!(f.admin("b", "stale", resolve), Err(Error::Stale));
    let expected = f.view("b").session.version;
    f.apply(
        "b",
        "fresh-request",
        ExchangeCommand::RequestAuthority {
            expected,
            proposal: Some(proposal),
            needed: Operation::Commit,
        },
    )
    .unwrap();
    let pending = f.view("b").pending_authority[0].clone();
    f.admin(
        "b",
        "fresh-response",
        HostExchangeCommand::ResolveAuthority {
            request: pending.pin,
            mandate: pending.mandate,
            resume: true,
        },
    )
    .unwrap();
    assert!(!f.view("b").holds.contains(&Hold::Authority));
    assert!(f.view("b").agreement.is_none());
}

#[test]
fn holds_and_expiry_have_explicit_authorized_resume_rules() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let expected = f.view("a").session.version;
    let hold = HostExchangeCommand::Hold {
        expected,
        hold: Hold::Policy,
        enabled: true,
    };
    assert_eq!(f.admin("b", "forged", hold.clone()), Err(Error::Denied));
    f.admin("a", "hold", hold).unwrap();
    f.source("offer", 1, serde_json::to_string(&terms(100)).unwrap());
    let expected = f.view("a").session.version;
    let make = |expected| ExchangeCommand::Propose {
        expected,
        counter: false,
        terms: terms(100),
        expires_at: time(40),
        dependencies: vec![],
        disclosure: OutboundContent::Source(pin("offer", 1)),
    };
    assert_eq!(f.apply("a", "held", make(expected)), Err(Error::Denied));
    f.admin(
        "a",
        "release",
        HostExchangeCommand::Hold {
            expected,
            hold: Hold::Policy,
            enabled: false,
        },
    )
    .unwrap();
    let expected = f.view("a").session.version;
    f.apply("a", "proposal", make(expected)).unwrap();
    f.now = time(50);
    let view = f.view("a");
    assert_eq!(view.state, SessionState::Expired);
    f.admin(
        "a",
        "expire",
        HostExchangeCommand::Expire {
            expected: view.session.version,
        },
    )
    .unwrap();
    assert_eq!(f.view("b").state, SessionState::Expired);
}

fn publish(
    roster: Version,
    object: Option<Pin>,
    operation: ExchangeOperation,
    recipients: &[&str],
    source: &str,
    deps: Vec<Pin>,
) -> ExchangeCommand {
    ExchangeCommand::Publish {
        roster,
        object,
        operation,
        recipients: members(recipients),
        dependencies: deps,
        disclosure: OutboundContent::Source(pin(source, 1)),
    }
}

#[test]
fn four_representatives_publish_independently_and_targeted_work_stays_targeted() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.source("engineering", 1, "Engineering evidence".into());
    f.source("sales", 1, "Sales perspective".into());
    f.source("correction", 1, "Engineering correction".into());
    let a = f
        .apply(
            "a",
            "engineering",
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["b"],
                "engineering",
                vec![],
            ),
        )
        .unwrap()
        .object
        .unwrap();
    assert_eq!(f.view("b").objects.len(), 1);
    assert!(f.view("c").objects.is_empty());
    f.apply(
        "b",
        "sales",
        publish(
            Version(1),
            None,
            ExchangeOperation::Contribute,
            &["a", "c", "d"],
            "sales",
            vec![],
        ),
    )
    .unwrap();
    // The global session version advanced, but the delayed response depends on
    // only its own object and unchanged roster/source versions.
    f.apply(
        "a",
        "correction",
        publish(
            Version(1),
            Some(a.clone()),
            ExchangeOperation::Correct,
            &["b"],
            "correction",
            vec![],
        ),
    )
    .unwrap();
    assert_eq!(
        f.view("b")
            .objects
            .iter()
            .find(|o| o.author == RepresentativeId::from("a"))
            .unwrap()
            .pin
            .version,
        Version(2)
    );
    let before = (f.book.clone(), f.info.clone());
    assert_eq!(
        f.apply(
            "a",
            "stale",
            publish(
                Version(1),
                Some(a),
                ExchangeOperation::Correct,
                &["b"],
                "correction",
                vec![]
            )
        ),
        Err(Error::Stale)
    );
    assert_eq!((f.book.clone(), f.info.clone()), before);
    for (id, op) in [
        ("c", ExchangeOperation::Interpret),
        ("d", ExchangeOperation::RequestInvestigation),
    ] {
        f.apply(
            id,
            id,
            publish(Version(1), None, op, &["a", "b"], "sales", vec![]),
        )
        .unwrap();
    }
    assert!(f.view("b").objects.len() >= 3);
    let expected = f.view("a").session.version;
    assert!(
        f.apply(
            "a",
            "no-consensus-shortcut",
            ExchangeCommand::Accept {
                expected,
                proposal: pin("made-up", 1)
            }
        )
        .is_err()
    );
    assert!(f.view("a").agreement.is_none());
}

#[test]
fn membership_change_preserves_dissent_and_requires_current_roster() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.source("dissent", 1, "Unresolved objection".into());
    f.apply(
        "d",
        "object",
        publish(
            Version(1),
            None,
            ExchangeOperation::Assess,
            &["a", "b"],
            "dissent",
            vec![],
        ),
    )
    .unwrap();
    let change = HostExchangeCommand::Membership {
        expected_roster: Version(1),
        participants: members(&["a", "b", "c"]),
    };
    assert_eq!(f.admin("b", "forgery", change.clone()), Err(Error::Denied));
    f.admin("a", "change", change).unwrap();
    let view = f.view("b");
    assert_eq!(view.roster, Version(2));
    assert_eq!(view.objects[0].text, "Unresolved objection");
    assert!(view.objects[0].stale_roster);
    assert_eq!(
        f.apply(
            "b",
            "old-roster",
            publish(
                Version(1),
                None,
                ExchangeOperation::Assess,
                &["a"],
                "dissent",
                vec![]
            )
        ),
        Err(Error::Stale)
    );
    assert!(
        f.with(|b, i, g| b.project(i, g, &actor("d"), &"session".into(), &"d".into()))
            .is_err()
    );
}

#[test]
fn unauthorized_audiences_and_stale_dependencies_cannot_publish() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.source("source", 1, "evidence".into());
    let before = (f.book.clone(), f.info.clone());
    assert!(
        f.apply(
            "a",
            "unknown",
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["missing"],
                "source",
                vec![]
            )
        )
        .is_err()
    );
    assert_eq!((f.book.clone(), f.info.clone()), before);
    f.source("source", 2, "changed".into());
    assert_eq!(
        f.apply(
            "a",
            "stale",
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["b"],
                "source",
                vec![pin("source", 1)]
            )
        ),
        Err(Error::Denied)
    );
}

#[test]
fn protocol_control_notices_cannot_be_forged_through_the_raw_mailbox() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let content:OutboundContent=serde_json::from_value(serde_json::json!({"Protocol":{"session":"session","operation":"Accept","object":null,"payload":null}})).unwrap();
    let command = SendMessage {
        id: "forged".into(),
        sender: "a".into(),
        recipients: members(&["b"]),
        resource: "shared".into(),
        purpose: "exchange".into(),
        route: MessageRoute::SharedContribution,
        content,
    };
    assert_eq!(
        f.with(|_, i, g| i.send(g, &actor("a"), "forged", command)),
        Err(Error::Denied)
    );
    assert!(f.view("a").agreement.is_none());
}

struct CeilingStrategy(i64);
impl ExchangeStrategy for CeilingStrategy {
    fn propose(&mut self, input: &ExchangeStrategyInput) -> Result<Option<ExchangeCommand>, Error> {
        let Some(offer) = &input.exchange.offer else {
            return Ok(None);
        };
        let Some(TermValue::Integer(price)) = offer.terms.terms.get("price") else {
            return Err(Error::Invalid);
        };
        let expected = input.exchange.session.version;
        Ok(Some(
            if *price <= self.0 && input.legal_operations.contains(&ExchangeOperation::Accept) {
                ExchangeCommand::Accept {
                    expected,
                    proposal: offer.pin.clone(),
                }
            } else {
                ExchangeCommand::Reject {
                    expected,
                    proposal: offer.pin.clone(),
                }
            },
        ))
    }
}

#[test]
fn independent_strategy_evaluates_its_own_constraints_without_a_shared_utility() {
    for (ceiling, agrees) in [(110, true), (80, false)] {
        let mut f = Fixture::new(ExchangeProfile::Bilateral);
        let proposal = f.propose("a", "offer", 100, false).object.unwrap();
        f.accept("a", "a-accept", proposal).unwrap();
        let context = f
            .with(|_, i, g| {
                i.prepare_context(g, &actor("b"), &"b".into(), &"exchange".into(), vec![])
            })
            .unwrap();
        let input = f
            .with(|b, i, g| b.strategy_input(i, g, &actor("b"), &"session".into(), &context))
            .unwrap();
        assert_eq!(input.context.principal, PrincipalRef::from("b"));
        let command = CeilingStrategy(ceiling).propose(&input).unwrap().unwrap();
        f.apply("b", "strategy", command).unwrap();
        assert_eq!(f.view("a").agreement.is_some(), agrees);
    }
}

#[test]
fn structured_commitment_amounts_obey_each_principals_authority_ceiling() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    f.revise("b", |m| {
        m.constraints.amount_ceilings.insert("shared".into(), 90);
    });
    let mut offer = terms(100);
    offer
        .commitments
        .insert("b".into(), BTreeMap::from([("shared".into(), 100)]));
    f.source("bounded-offer", 1, serde_json::to_string(&offer).unwrap());
    let expected = f.view("a").session.version;
    let receipt = f
        .apply(
            "a",
            "bounded-offer",
            ExchangeCommand::Propose {
                expected,
                counter: false,
                terms: offer,
                expires_at: time(40),
                dependencies: vec![],
                disclosure: OutboundContent::Source(pin("bounded-offer", 1)),
            },
        )
        .unwrap();
    assert_eq!(
        f.accept("b", "too-large", receipt.object.unwrap()),
        Err(Error::Denied)
    );
    let context = f
        .with(|_, i, g| i.prepare_context(g, &actor("b"), &"b".into(), &"exchange".into(), vec![]))
        .unwrap();
    let input = f
        .with(|b, i, g| b.strategy_input(i, g, &actor("b"), &"session".into(), &context))
        .unwrap();
    assert!(!input.legal_operations.contains(&ExchangeOperation::Accept));
}

#[test]
fn targeted_mandate_does_not_require_permission_for_every_other_participant() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.revise("a", |m| {
        m.scope.recipients = BTreeSet::from(["b".into()]);
    });
    f.source("targeted", 1, "Only this permitted audience".into());
    f.apply(
        "a",
        "targeted",
        publish(
            Version(1),
            None,
            ExchangeOperation::Contribute,
            &["b"],
            "targeted",
            vec![],
        ),
    )
    .unwrap();
    assert_eq!(f.view("b").objects.len(), 1);
    assert!(f.view("c").objects.is_empty());
    assert_eq!(
        f.apply(
            "a",
            "outside",
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["c"],
                "targeted",
                vec![]
            )
        ),
        Err(Error::Denied)
    );
}

#[test]
fn protocol_queries_use_catalog_budget_and_cannot_escape_their_session() {
    for (session_limit, catalog_limit) in [(1, 10), (5, 1)] {
        let mut f = Fixture::limited(ExchangeProfile::Bilateral, 64, session_limit, 64);
        let catalog = QuestionCatalog {
            pin: pin("questions", 1),
            owner: "a".into(),
            session: "session".into(),
            resource: "shared".into(),
            purpose: "exchange".into(),
            recipients: BTreeSet::from(["a".into(), "b".into()]),
            max_queries: catalog_limit,
            max_per_family: catalog_limit,
            max_precision: 1,
            questions: vec![CatalogQuestion {
                name: "fit".into(),
                aliases: BTreeSet::from(["acceptable".into()]),
                family: "fit".into(),
                precision: 1,
                text: "Is the proposed category acceptable?".into(),
            }],
        };
        let mut wrong = catalog.clone();
        wrong.pin = pin("wrong-session", 1);
        wrong.session = "another-session".into();
        f.with(|_, i, g| i.put_catalog(g, &human("a"), "wrong-catalog", wrong))
            .unwrap();
        let before = (f.book.clone(), f.info.clone());
        assert_eq!(
            f.apply(
                "a",
                "wrong-session",
                ExchangeCommand::Ask {
                    disclosure: OutboundContent::Question {
                        catalog: pin("wrong-session", 1),
                        name: "fit".into()
                    },
                    recipients: members(&["b"]),
                }
            ),
            Err(Error::Denied)
        );
        assert_eq!((f.book.clone(), f.info.clone()), before);
        f.with(|_, i, g| i.put_catalog(g, &human("a"), "catalog", catalog))
            .unwrap();
        let question = |name: &str| ExchangeCommand::Ask {
            disclosure: OutboundContent::Question {
                catalog: pin("questions", 1),
                name: name.into(),
            },
            recipients: members(&["b"]),
        };
        f.apply("a", "ask", question("fit")).unwrap();
        let before = (f.book.clone(), f.info.clone());
        assert_eq!(
            f.apply("a", "repeat", question("acceptable")),
            Err(Error::Limit)
        );
        assert_eq!((f.book.clone(), f.info.clone()), before);
    }
}

#[test]
fn unrelated_updates_do_not_invalidate_delayed_dependency_pinned_contributions() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.source("evidence", 1, "stable evidence".into());
    f.source("other", 1, "unrelated".into());
    let delayed = publish(
        Version(1),
        None,
        ExchangeOperation::Interpret,
        &["a"],
        "evidence",
        vec![pin("evidence", 1)],
    );
    f.apply(
        "c",
        "unrelated",
        publish(
            Version(1),
            None,
            ExchangeOperation::Contribute,
            &["a"],
            "other",
            vec![],
        ),
    )
    .unwrap();
    f.apply("b", "delayed", delayed).unwrap();
    assert_eq!(f.view("a").objects.len(), 2);
    f.source("evidence", 2, "material correction".into());
    assert_eq!(f.view("a").objects.len(), 1);
    assert_eq!(f.view("a").objects[0].text, "unrelated");
}

#[test]
fn authored_message_and_queue_bounds_hold_without_partial_protocol_writes() {
    for queued in [1, 64] {
        let max_messages = if queued == 1 { 64 } else { 2 };
        let mut f = Fixture::limited(ExchangeProfile::Bilateral, max_messages, 5, queued);
        f.source("offer", 1, serde_json::to_string(&terms(100)).unwrap());
        let expected = f.view("a").session.version;
        let command = ExchangeCommand::Propose {
            expected,
            counter: false,
            terms: terms(100),
            expires_at: time(40),
            dependencies: vec![],
            disclosure: OutboundContent::Source(pin("offer", 1)),
        };
        let before = (f.book.clone(), f.info.clone());
        assert_eq!(f.apply("a", "bounded", command.clone()), Err(Error::Limit));
        assert_eq!((f.book.clone(), f.info.clone()), before);
        if queued == 1 {
            f.with(|_, i, g| i.consume(g, &actor("b"), &"b".into(), &"exchange".into(), 1))
                .unwrap();
            f.apply("a", "now-fits", command).unwrap();
        }
    }
}

#[test]
fn declining_authority_does_not_turn_the_pending_offer_into_agreement() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    let proposal = f.propose("a", "offer", 100, false).object.unwrap();
    let expected = f.view("b").session.version;
    f.apply(
        "b",
        "request",
        ExchangeCommand::RequestAuthority {
            expected,
            proposal: Some(proposal),
            needed: Operation::Accept,
        },
    )
    .unwrap();
    let pending = f.view("b").pending_authority[0].clone();
    f.admin(
        "b",
        "decline",
        HostExchangeCommand::ResolveAuthority {
            request: pending.pin,
            mandate: pending.mandate,
            resume: false,
        },
    )
    .unwrap();
    let view = f.view("a");
    assert_eq!(view.state, SessionState::Active);
    assert!(view.offer.is_none());
    assert!(view.agreement.is_none());
}

#[test]
fn replay_agreement_model() {
    use serde_json::{Value, json};
    for line in include_str!("fixtures/Agreement.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut f = Fixture::new(ExchangeProfile::Bilateral);
        let mut offer = None;
        for (i, event) in case["events"].as_array().unwrap().iter().enumerate() {
            let key = format!("trace-{i}");
            match event.as_str().unwrap() {
                "Propose" => offer = f.propose("a", &key, 100, false).object,
                "Counter" => offer = f.propose("b", &key, 90, true).object,
                "AcceptA" | "AcceptB" => {
                    let party = if event == "AcceptA" { "a" } else { "b" };
                    f.accept(party, &key, offer.clone().unwrap()).unwrap();
                }
                other => panic!("unknown event {other}"),
            }
        }
        // Inspect the trusted backup to compare both individual votes as well as the result.
        let state = &serde_json::to_value(&f.book).unwrap()["sessions"]["session"];
        let vote = |id: &str| {
            state["acceptances"][id]["proposal"]["version"]
                .as_u64()
                .unwrap_or(0)
        };
        let actual = json!({
            "a":vote("a"), "b":vote("b"),
            "offer":state["record"]["active_proposal"]["version"],
            "agreed":state["agreements"][0]["proposal"]["version"].as_u64().unwrap_or(0)
        });
        assert_eq!(actual, case["expected"], "{line}");
        assert_eq!(
            f.view("a").state == SessionState::Agreed,
            actual["agreed"] != 0
        );
    }
}

#[test]
fn deliberation_withdrawal_replays_after_membership_ends() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    let cmd = ExchangeCommand::Withdraw {
        expected: f.view("b").session.version,
    };
    let receipt = f.apply("b", "leave", cmd.clone()).unwrap();
    let before = (f.book.clone(), f.info.clone());
    assert_eq!(f.apply("b", "leave", cmd.clone()), Ok(receipt));
    assert_eq!(f.apply("b", "another", cmd), Err(Error::Denied));
    assert_eq!((f.book, f.info), before);
}

#[test]
fn unreadable_delivery_does_not_block_the_next_visible_sequence() {
    let mut f = Fixture::new(ExchangeProfile::Bilateral);
    f.source("test", 1, "example".into());
    for (id, resource) in [("one", "private-a"), ("two", "shared")] {
        f.with(|_, i, g| {
            i.send(
                g,
                &actor("a"),
                id,
                SendMessage {
                    id: id.into(),
                    sender: "a".into(),
                    recipients: members(&["b"]),
                    resource: resource.into(),
                    purpose: "exchange".into(),
                    route: MessageRoute::SharedContribution,
                    content: OutboundContent::Source(pin("test", 1)),
                },
            )
        })
        .unwrap();
    }
    f.with(|_, i, g| {
        let recipient = "b".into();
        let purpose = "exchange".into();
        i.consume(g, &actor("b"), &recipient, &purpose, 1).unwrap();
        let items = i.inbox(g, &actor("b"), &recipient, &purpose).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].sequence, 3);
        assert_eq!(
            i.consume(g, &actor("b"), &recipient, &purpose, 2),
            Err(Error::Denied)
        );
        assert_eq!(i.consume(g, &actor("b"), &recipient, &purpose, 3), Ok(()));
    });
}

#[test]
fn strategy_offers_targeted_proposals_in_deliberation() {
    let mut f = Fixture::new(ExchangeProfile::Deliberation);
    f.revise("a", |m| m.scope.recipients = BTreeSet::from(["b".into()]));
    f.source("targeted", 1, "An alternative for B".into());
    let input = f.with(|book, info, gate| {
        let context = info
            .prepare_context(gate, &actor("a"), &"a".into(), &"exchange".into(), vec![])
            .unwrap();
        book.strategy_input(info, gate, &actor("a"), &"session".into(), &context)
            .unwrap()
    });
    f.apply(
        "a",
        "publish",
        publish(
            Version(1),
            None,
            ExchangeOperation::Propose,
            &["b"],
            "targeted",
            vec![],
        ),
    )
    .unwrap();
    assert!(input.legal_operations.contains(&ExchangeOperation::Propose));
}

#[test]
fn strategy_input_limits_the_combined_projection() {
    let mut f = Fixture::configured(ExchangeProfile::Deliberation, 64, 5, 64, "case", 512);
    for name in ["first", "second"] {
        f.source(name, 1, "x".repeat(400));
        f.apply(
            "a",
            name,
            publish(
                Version(1),
                None,
                ExchangeOperation::Contribute,
                &["b"],
                name,
                vec![],
            ),
        )
        .unwrap();
    }
    f.source("details", 1, "y".repeat(900));
    let context = f
        .with(|_, i, g| {
            i.prepare_context(
                g,
                &actor("b"),
                &"b".into(),
                &"exchange".into(),
                vec![pin("details", 1)],
            )
        })
        .unwrap();
    let input = f.with(|b, i, g| b.strategy_input(i, g, &actor("b"), &"session".into(), &context));
    assert_eq!(input, Err(Error::Limit));
}

#[test]
fn strategy_input_accepts_exact_wire_size_and_rejects_one_less() {
    let input = |limit| {
        let mut f = Fixture::configured(ExchangeProfile::Bilateral, 64, 5, 64, "case", limit);
        f.propose("a", "offer", 90, false);
        f.source("evidence", 1, "quoted \"value\"".into());
        f.with(|b, i, g| {
            let context = i.prepare_context(
                g,
                &actor("b"),
                &"b".into(),
                &"exchange".into(),
                vec![pin("evidence", 1)],
            )?;
            b.strategy_input(i, g, &actor("b"), &"session".into(), &context)
        })
    };
    let expected = input(8192).unwrap();
    let bytes = serde_json::to_vec(&expected).unwrap().len();
    assert_eq!(input(bytes), Ok(expected));
    assert_eq!(input(bytes - 1), Err(Error::Limit));
}
