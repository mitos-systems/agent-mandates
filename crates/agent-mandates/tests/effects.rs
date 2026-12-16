use agent_mandates::*;
#[path = "support/effects.rs"]
mod support;
use support::*;

#[test]
fn exact_human_approval_cannot_be_replaced_by_actor_or_changed_payload() {
    let (registry, authority, mut book, mut policy) =
        fixture(&[Operation::Commit, Operation::Dispatch]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let planned = book
        .plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "plan",
            &pin("decision"),
        )
        .unwrap();
    assert_eq!(
        registry.authorize(
            &"agent-a".into(),
            &authority,
            &now,
            &"a".into(),
            &AccessRequest {
                operation: Operation::Commit,
                resources: policy.0.resources.clone(),
                recipients: policy.0.recipients.clone(),
                purpose: policy.0.purpose.clone(),
                amounts: policy.0.amounts.clone()
            }
        ),
        Err(Error::Denied)
    );
    assert_eq!(
        book.commit(&gate, &"agent-a".into(), &planned.action.pin),
        Err(Error::Denied)
    );
    let forged = AuthenticatedHuman {
        caller: "agent-a".into(),
        principal: "owner".into(),
    };
    assert_eq!(
        book.review(&gate, &forged, &planned.action.pin.id),
        Err(Error::Denied)
    );
    let review = book
        .review(&gate, &human(), &planned.action.pin.id)
        .unwrap();
    let mut changed = review.clone();
    changed.terms.payload.push('!');
    assert_eq!(book.approve(&gate, &human(), changed), Err(Error::Stale));
    book.approve(&gate, &human(), review).unwrap();
    let committed = book
        .commit(&gate, &"agent-a".into(), &planned.action.pin)
        .unwrap();
    assert!(committed.committed);
    assert_eq!(committed.action.state, ActionState::Authorized);
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(2));
    policy.0.payload.push('!');
    let stale = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    assert_eq!(
        book.begin_dispatch(&stale, &"agent-a".into(), &committed.action.pin),
        Err(Error::Stale)
    );
}

#[test]
fn sibling_reservations_share_capacity_and_failed_admission_is_atomic() {
    let (registry, authority, mut book, policy) = fixture(&[]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let a = book
        .plan(&gate, &"agent-a".into(), &"a".into(), "a", &pin("decision"))
        .unwrap();
    let b = book
        .plan(&gate, &"agent-b".into(), &"b".into(), "b", &pin("decision"))
        .unwrap();
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(5));
    let a = book
        .commit(&gate, &"agent-a".into(), &a.action.pin)
        .unwrap();
    let before = book.clone();
    assert_eq!(
        book.commit(&gate, &"agent-b".into(), &b.action.pin),
        Err(Error::Limit)
    );
    assert_eq!(book, before);
    book.cancel(&registry, &authority, &now, &human(), &a.action.pin)
        .unwrap();
    book.commit(&gate, &"agent-b".into(), &b.action.pin)
        .unwrap();
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(2));
    assert_eq!(book.available(&"owner".into(), &"credits".into()), Ok(10));
}

#[test]
fn unknown_delivery_survives_restart_and_revocation_without_repeat_dispatch() {
    let (mut registry, authority, mut book, policy) = fixture(&[]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let p = book
        .plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "secret-retry-label",
            &pin("decision"),
        )
        .unwrap();
    let c = book
        .commit(&gate, &"agent-a".into(), &p.action.pin)
        .unwrap();
    let d = book
        .begin_dispatch(&gate, &"agent-a".into(), &c.action.pin)
        .unwrap();
    let json = serde_json::to_string(&book).unwrap();
    assert!(!json.contains("secret-retry-label"));
    let mut restored: EffectBook = serde_json::from_str(&json).unwrap();
    assert_eq!(
        restored.begin_dispatch(&gate, &"agent-a".into(), &d.action.pin),
        Err(Error::Invalid)
    );
    let u = restored
        .observe(
            &now,
            &d.action.pin,
            DeliveryObservation {
                connector: pin("fake"),
                dispatch_key: d.action.dispatch_key.clone(),
                outcome: DeliveryOutcome::Unknown,
            },
        )
        .unwrap();
    assert_eq!(restored.available(&"owner".into(), &"slots".into()), Ok(2));
    assert_eq!(
        restored.cancel(&registry, &authority, &now, &human(), &u.action.pin),
        Err(Error::Invalid)
    );
    let expected = registry.representative(&"a".into()).unwrap().version;
    registry
        .apply(
            &"human".into(),
            &authority,
            &time(3),
            "revoke",
            Command::Transition {
                id: "a".into(),
                expected,
                to: Lifecycle::Revoked,
            },
        )
        .unwrap();
    let succeeded = restored
        .observe(
            &time(4),
            &u.action.pin,
            DeliveryObservation {
                connector: pin("fake"),
                dispatch_key: d.action.dispatch_key,
                outcome: DeliveryOutcome::Succeeded {
                    receipt: pin("provider-receipt"),
                },
            },
        )
        .unwrap();
    assert_eq!(succeeded.action.state, ActionState::Succeeded);
    assert_eq!(succeeded.action.attempts, 1);
    let receipt = restored
        .human_receipt(&authority, &human(), &succeeded.action.pin.id)
        .unwrap();
    assert_eq!(receipt.state, ActionState::Succeeded);
    assert!(
        !serde_json::to_string(&receipt)
            .unwrap()
            .contains("Exactly reviewed payload")
    );
    assert_eq!(restored.available(&"owner".into(), &"slots".into()), Ok(2));
}

#[test]
fn changed_mandate_and_missing_commit_capability_block_effects() {
    let (mut registry, authority, mut book, policy) = fixture(&[]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let p = book
        .plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "plan",
            &pin("decision"),
        )
        .unwrap();
    let c = book
        .commit(&gate, &"agent-a".into(), &p.action.pin)
        .unwrap();
    let rep = registry.representative(&"a".into()).unwrap();
    let mut mandate = rep.mandate.clone();
    mandate.version = Version(2);
    mandate.scope.operations.remove(&Operation::Commit);
    registry
        .apply(
            &"human".into(),
            &authority,
            &now,
            "revise",
            Command::Revise {
                id: "a".into(),
                expected: rep.version,
                mandate: Box::new(mandate),
            },
        )
        .unwrap();
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    assert_eq!(
        book.begin_dispatch(&gate, &"agent-a".into(), &c.action.pin),
        Err(Error::Denied)
    );
    assert_eq!(
        book.plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "different",
            &pin("decision")
        ),
        Err(Error::Denied)
    );
}

#[test]
fn definite_failure_releases_resources_and_wrong_connector_cannot_claim_delivery() {
    let (registry, authority, mut book, policy) = fixture(&[]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let p = book
        .plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "plan",
            &pin("decision"),
        )
        .unwrap();
    assert_eq!(
        book.plan(
            &gate,
            &"agent-a".into(),
            &"a".into(),
            "plan",
            &pin("different")
        ),
        Err(Error::Conflict)
    );
    let c = book
        .commit(&gate, &"agent-a".into(), &p.action.pin)
        .unwrap();
    let d = book
        .begin_dispatch(&gate, &"agent-a".into(), &c.action.pin)
        .unwrap();
    let mut observation = DeliveryObservation {
        connector: pin("imposter"),
        dispatch_key: d.action.dispatch_key.clone(),
        outcome: DeliveryOutcome::Failed {
            receipt: pin("definitely-not-delivered"),
        },
    };
    assert_eq!(
        book.observe(&now, &d.action.pin, observation.clone()),
        Err(Error::Denied)
    );
    observation.connector = pin("fake");
    book.observe(&now, &d.action.pin, observation).unwrap();
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(5));
}

#[test]
fn replay_dispatch_model() {
    use serde_json::{Value, json};
    for line in include_str!("fixtures/Dispatch.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let (registry, authority, mut book, policy) = fixture(&[Operation::Dispatch]);
        let now = time(2);
        let gate = EffectGate {
            registry: &registry,
            authority: &authority,
            now: &now,
            policy: &policy,
        };
        let actor = "agent-a".into();
        let mut record = book
            .plan(&gate, &actor, &"a".into(), "test", &pin("decision"))
            .unwrap();
        for event in case["events"].as_array().unwrap() {
            let p = &record.action.pin;
            record = match event.as_str().unwrap() {
                "Approve" => {
                    let review = book.review(&gate, &human(), &p.id).unwrap();
                    book.approve(&gate, &human(), review).unwrap();
                    book.host_record(&p.id).cloned()
                }
                "Commit" => book.commit(&gate, &actor, p),
                "Send" => book.begin_dispatch(&gate, &actor, p),
                "Cancel" => book.cancel(&registry, &authority, &now, &human(), p),
                observation => book.observe(
                    &now,
                    p,
                    DeliveryObservation {
                        connector: pin("fake"),
                        dispatch_key: record.action.dispatch_key.clone(),
                        outcome: match observation {
                            "Success" => DeliveryOutcome::Succeeded {
                                receipt: pin("receipt"),
                            },
                            "Failure" => DeliveryOutcome::Failed {
                                receipt: pin("receipt"),
                            },
                            "Unknown" => DeliveryOutcome::Unknown,
                            other => panic!("unknown event {other}"),
                        },
                    },
                ),
            }
            .unwrap();
            book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
            assert_eq!(book.host_record(&record.action.pin.id).unwrap(), &record);
        }
        let available = book.available(&"owner".into(), &"slots".into()).unwrap();
        assert!(matches!(available, 2 | 5));
        let actual = json!({
            "attempts": record.action.attempts,
            "phase": record.action.state,
            "held": available == 2,
            "approved": record.approval.is_some()
        });
        assert_eq!(actual, case["expected"], "{line}");
        if record.action.attempts > 0 {
            let before = book.clone();
            assert_eq!(
                book.begin_dispatch(&gate, &actor, &record.action.pin),
                Err(Error::Invalid)
            );
            assert_eq!(book, before);
        }
    }
}

#[test]
fn dispatch_only_approval_can_follow_a_commitment() {
    let (registry, authority, mut book, policy) = fixture(&[Operation::Dispatch]);
    let now = time(2);
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &policy,
    };
    let actor = "agent-a".into();
    let planned = book
        .plan(&gate, &actor, &"a".into(), "plan", &pin("decision"))
        .unwrap();
    let early_review = book
        .review(&gate, &human(), &planned.action.pin.id)
        .unwrap();
    let committed = book.commit(&gate, &actor, &planned.action.pin).unwrap();
    assert_eq!(
        book.approve(&gate, &human(), early_review),
        Err(Error::Stale)
    );
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(2));
    assert_eq!(
        book.begin_dispatch(&gate, &actor, &committed.action.pin),
        Err(Error::Denied)
    );
    let review = book
        .review(&gate, &human(), &committed.action.pin.id)
        .unwrap();
    book.approve(&gate, &human(), review.clone()).unwrap();
    assert_eq!(book.approve(&gate, &human(), review), Err(Error::Invalid));
    let sending = book
        .begin_dispatch(&gate, &actor, &committed.action.pin)
        .unwrap();
    book.validate_dispatch(&gate, &actor, &sending.action.pin)
        .unwrap();
    assert_eq!(book.available(&"owner".into(), &"slots".into()), Ok(2));
}
