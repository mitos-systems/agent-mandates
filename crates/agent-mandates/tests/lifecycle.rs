use agent_mandates::*;
use std::collections::{BTreeMap, BTreeSet};

fn time(value: u64) -> TimePoint {
    TimePoint {
        domain: "fixture-ticks".into(),
        value,
    }
}

fn authority() -> AuthoritySnapshot {
    AuthoritySnapshot {
        fresh: true,
        principals: BTreeMap::from([
            (
                "principal".into(),
                IssuanceAuthority {
                    version: Version(1),
                    issuers: BTreeSet::from(["human".into()]),
                },
            ),
            (
                "other".into(),
                IssuanceAuthority {
                    version: Version(1),
                    issuers: BTreeSet::from(["other-human".into()]),
                },
            ),
        ]),
    }
}

fn limits() -> Limits {
    Limits {
        active_instances: 8,
        active_per_principal: 4,
        retained_instances: 16,
        command_receipts: 100,
        delegation_depth: 3,
        context_refs: 8,
        text_bytes: 256,
        scope_entries: 16,
    }
}

fn registry() -> Registry {
    Registry::new(
        time(0),
        limits(),
        BTreeMap::from([("principal".into(), 100), ("other".into(), 100)]),
    )
}

fn mandate(id: &str, budget: u64) -> ExecutionMandate {
    ExecutionMandate {
        id: MandateId(format!("mandate-{id}")),
        version: Version(1),
        issuer: "human".into(),
        principal: "principal".into(),
        representative: id.into(),
        objective: "Pursue the authorized objective".into(),
        scope: Scope {
            operations: BTreeSet::from([Operation::Read, Operation::Delegate, Operation::Propose]),
            resources: BTreeSet::from(["resource".into()]),
            recipients: BTreeSet::from(["other".into()]),
            purposes: BTreeSet::from(["evaluate".into()]),
        },
        constraints: AuthorityConstraints {
            not_before: 0,
            amount_ceilings: BTreeMap::from([("resource".into(), 10)]),
            approval_required: BTreeSet::new(),
        },
        expires_at: time(100),
        parent: None,
        issuance_version: Version(1),
        delegation_depth: 3,
        budget,
    }
}

fn spawn(m: ExecutionMandate) -> Command {
    Command::Spawn {
        actor: CallerId(format!("actor-{}", m.representative.0)),
        mandate: Box::new(m),
    }
}

fn apply(r: &mut Registry, key: &str, command: Command) -> Result<Receipt, Error> {
    r.apply(&"human".into(), &authority(), &time(1), key, command)
}

fn version(r: &Registry, id: &str) -> Version {
    r.representative(&id.into()).unwrap().version
}

fn transition(r: &mut Registry, id: &str, to: Lifecycle) -> Result<Receipt, Error> {
    let expected = version(r, id);
    apply(
        r,
        &format!("{id}-{to:?}-{}", expected.0),
        Command::Transition {
            id: id.into(),
            expected,
            to,
        },
    )
}

fn active(r: &mut Registry, id: &str, budget: u64) {
    apply(r, &format!("spawn-{id}"), spawn(mandate(id, budget))).unwrap();
    transition(r, id, Lifecycle::Active).unwrap();
}

fn child(id: &str, parent: &ExecutionMandate, budget: u64) -> ExecutionMandate {
    let mut m = parent.clone();
    m.id = MandateId(format!("mandate-{id}"));
    m.representative = id.into();
    m.version = Version(1);
    m.parent = Some(MandateBinding {
        id: parent.id.clone(),
        version: parent.version,
    });
    m.budget = budget;
    m.delegation_depth -= 1;
    m
}

fn read() -> AccessRequest {
    AccessRequest {
        operation: Operation::Read,
        resources: BTreeSet::from(["resource".into()]),
        recipients: BTreeSet::new(),
        purpose: "evaluate".into(),
        amounts: BTreeMap::new(),
    }
}

fn allowed(
    r: &Registry,
    id: &str,
    auth: &AuthoritySnapshot,
    now: u64,
) -> Result<Vec<MandateBinding>, Error> {
    r.authorize(
        &CallerId(format!("actor-{id}")),
        auth,
        &time(now),
        &id.into(),
        &read(),
    )
}

#[test]
fn unauthorized_spawn_and_unknown_ids_do_not_change_state() {
    let mut r = registry();
    let before = r.clone();
    assert_eq!(
        r.apply(
            &"intruder".into(),
            &authority(),
            &time(1),
            "x",
            spawn(mandate("a", 20))
        ),
        Err(Error::Denied)
    );
    assert_eq!(r, before);
    assert_eq!(allowed(&r, "missing", &authority(), 1), Err(Error::Denied));
}

#[test]
fn retries_survive_restart_and_changed_payload_conflicts() {
    let mut r = registry();
    let command = spawn(mandate("a", 50));
    let receipt = apply(&mut r, "spawn", command.clone()).unwrap();
    let json = serde_json::to_string(&r).unwrap();
    let mut restored: Registry = serde_json::from_str(&json).unwrap();
    assert_eq!(apply(&mut restored, "spawn", command), Ok(receipt));
    assert_eq!(restored, r);
    assert_eq!(
        apply(&mut restored, "spawn", spawn(mandate("a", 60))),
        Err(Error::Conflict)
    );
    assert_eq!(
        restored
            .principal_budget(&"principal".into())
            .unwrap()
            .available,
        50
    );
}

#[test]
fn lifecycle_is_explicit_and_terminal_instances_never_resume() {
    let mut r = registry();
    active(&mut r, "a", 50);
    transition(&mut r, "a", Lifecycle::Paused).unwrap();
    assert_eq!(allowed(&r, "a", &authority(), 1), Err(Error::Denied));
    transition(&mut r, "a", Lifecycle::Active).unwrap();
    assert!(allowed(&r, "a", &authority(), 1).is_ok());
    transition(&mut r, "a", Lifecycle::Completed).unwrap();
    assert_eq!(
        transition(&mut r, "a", Lifecycle::Active),
        Err(Error::Denied)
    );
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap().available,
        100
    );
}

#[test]
fn child_allocations_are_reserved_not_cloned_and_unused_funds_return() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let parent = r.representative(&"a".into()).unwrap().mandate.clone();
    apply(&mut r, "child", spawn(child("b", &parent, 50))).unwrap();
    assert_eq!(
        apply(&mut r, "sibling", spawn(child("c", &parent, 21))),
        Err(Error::Limit)
    );
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    let expected = version(&r, "b");
    apply(
        &mut r,
        "spend",
        Command::Spend {
            id: "b".into(),
            expected,
            amount: 12,
        },
    )
    .unwrap();
    transition(&mut r, "b", Lifecycle::Completed).unwrap();
    assert_eq!(r.representative(&"a".into()).unwrap().available_budget, 58);
    transition(&mut r, "a", Lifecycle::Cancelled).unwrap();
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap(),
        &PrincipalBudget {
            available: 88,
            spent: 12
        }
    );
}

#[test]
fn agent_can_delegate_only_under_its_own_explicit_capability() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let mut m = child("b", &r.representative(&"a".into()).unwrap().mandate, 20);
    m.issuer = "actor-a".into();
    r.apply(&"actor-a".into(), &authority(), &time(1), "child", spawn(m))
        .unwrap();
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    assert_eq!(allowed(&r, "b", &authority(), 1).unwrap().len(), 2);
    let mut forged = child("c", &r.representative(&"a".into()).unwrap().mandate, 20);
    forged.issuer = "actor-b".into();
    assert_eq!(
        r.apply(
            &"actor-b".into(),
            &authority(),
            &time(1),
            "forged",
            spawn(forged)
        ),
        Err(Error::Denied)
    );
}

#[test]
fn attenuation_rejects_each_dimension_and_is_atomic() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let parent = r.representative(&"a".into()).unwrap().mandate.clone();
    let base = child("b", &parent, 20);
    type MandateMutation = Box<dyn Fn(&mut ExecutionMandate)>;
    let mutations: Vec<MandateMutation> = vec![
        Box::new(|m| {
            m.scope.operations.insert(Operation::Dispatch);
        }),
        Box::new(|m| {
            m.scope.resources.insert("private".into());
        }),
        Box::new(|m| {
            m.scope.recipients.insert("outsider".into());
        }),
        Box::new(|m| {
            m.scope.purposes.insert("unrelated".into());
        }),
        Box::new(|m| {
            m.constraints.amount_ceilings.clear();
        }),
        Box::new(|m| {
            m.constraints.amount_ceilings.insert("resource".into(), 11);
        }),
        Box::new(|m| {
            m.expires_at.value = 101;
        }),
        Box::new(|m| {
            m.delegation_depth = 3;
        }),
        Box::new(|m| {
            m.principal = "other".into();
        }),
        Box::new(|m| {
            m.parent.as_mut().unwrap().version = Version(2);
        }),
    ];
    for mutate in mutations {
        let before = r.clone();
        let mut m = base.clone();
        mutate(&mut m);
        assert!(apply(&mut r, "invalid", spawn(m)).is_err());
        assert_eq!(r, before);
    }
}

#[test]
fn inherited_approval_and_not_before_constraints_cannot_be_removed() {
    let mut r = registry();
    let mut parent = mandate("a", 70);
    parent.constraints.not_before = 1;
    parent
        .constraints
        .approval_required
        .insert(Operation::Propose);
    apply(&mut r, "a", spawn(parent.clone())).unwrap();
    transition(&mut r, "a", Lifecycle::Active).unwrap();
    let mut m = child("b", &parent, 20);
    m.constraints.approval_required.clear();
    assert_eq!(apply(&mut r, "b", spawn(m)), Err(Error::Denied));
    let mut m = child("b", &parent, 20);
    m.constraints.not_before = 0;
    assert_eq!(apply(&mut r, "b", spawn(m)), Err(Error::Denied));
    let mut request = read();
    request.operation = Operation::Propose;
    assert_eq!(
        r.authorize(
            &"actor-a".into(),
            &authority(),
            &time(1),
            &"a".into(),
            &request
        ),
        Err(Error::Denied)
    );
}

#[test]
fn revocation_releases_descendants_once_and_blocks_access() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let b = child("b", &r.representative(&"a".into()).unwrap().mandate, 40);
    apply(&mut r, "b", spawn(b.clone())).unwrap();
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    apply(&mut r, "c", spawn(child("c", &b, 20))).unwrap();
    transition(&mut r, "c", Lifecycle::Active).unwrap();
    let receipt = transition(&mut r, "a", Lifecycle::Revoked).unwrap();
    assert_eq!(receipt.affected.len(), 3);
    for id in ["a", "b", "c"] {
        assert_eq!(allowed(&r, id, &authority(), 1), Err(Error::Denied));
    }
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap().available,
        100
    );
    assert_eq!(
        transition(&mut r, "b", Lifecycle::Cancelled),
        Err(Error::Denied)
    );
}

#[test]
fn expiry_unknown_freshness_and_changed_organization_block_the_gate() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let m = child("b", &r.representative(&"a".into()).unwrap().mandate, 20);
    apply(&mut r, "b", spawn(m)).unwrap();
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    assert_eq!(allowed(&r, "b", &authority(), 100), Err(Error::Denied));
    let mut unknown = authority();
    unknown.fresh = false;
    assert_eq!(allowed(&r, "b", &unknown, 1), Err(Error::Denied));
    let mut changed = authority();
    changed
        .principals
        .get_mut(&"principal".into())
        .unwrap()
        .version = Version(2);
    assert_eq!(allowed(&r, "b", &changed, 1), Err(Error::Denied));
    let mut removed = authority();
    removed
        .principals
        .get_mut(&"principal".into())
        .unwrap()
        .issuers
        .clear();
    assert_eq!(allowed(&r, "b", &removed, 1), Err(Error::Denied));
}

#[test]
fn revisions_invalidate_prepared_work_and_descendants() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let mut m = r.representative(&"a".into()).unwrap().mandate.clone();
    apply(&mut r, "b", spawn(child("b", &m, 20))).unwrap();
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    let expected = version(&r, "b");
    let context = BTreeMap::from([("evidence".into(), Version(1))]);
    apply(
        &mut r,
        "work",
        Command::Prepare {
            id: "b".into(),
            expected,
            work: "draft".into(),
            context: context.clone(),
        },
    )
    .unwrap();
    assert!(
        r.validate_prepared(
            &"actor-b".into(),
            &authority(),
            &time(1),
            &"b".into(),
            &context
        )
        .is_ok()
    );
    let changed = BTreeMap::from([("evidence".into(), Version(2))]);
    assert_eq!(
        r.validate_prepared(
            &"actor-b".into(),
            &authority(),
            &time(1),
            &"b".into(),
            &changed
        ),
        Err(Error::Stale)
    );
    m.version = Version(2);
    let expected = version(&r, "a");
    apply(
        &mut r,
        "revision",
        Command::Revise {
            id: "a".into(),
            expected,
            mandate: Box::new(m),
        },
    )
    .unwrap();
    assert_eq!(allowed(&r, "b", &authority(), 1), Err(Error::Stale));
    assert_eq!(
        r.validate_prepared(
            &"actor-b".into(),
            &authority(),
            &time(1),
            &"b".into(),
            &context
        ),
        Err(Error::Stale)
    );
}

#[test]
fn identity_parent_and_budget_cannot_be_reassigned_in_revision() {
    let mut r = registry();
    active(&mut r, "a", 70);
    for change in [0, 1, 2, 3] {
        let mut m = r.representative(&"a".into()).unwrap().mandate.clone();
        m.version = Version(2);
        match change {
            0 => m.principal = "other".into(),
            1 => m.representative = "other".into(),
            2 => {
                m.parent = Some(MandateBinding {
                    id: m.id.clone(),
                    version: Version(1),
                })
            }
            _ => m.budget += 1,
        }
        let expected = version(&r, "a");
        let before = r.clone();
        assert_eq!(
            apply(
                &mut r,
                "revision",
                Command::Revise {
                    id: "a".into(),
                    expected,
                    mandate: Box::new(m)
                }
            ),
            Err(Error::Invalid)
        );
        assert_eq!(r, before);
    }
}

#[test]
fn clocks_are_explicit_and_expiration_returns_budget() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let command = Command::Transition {
        id: "a".into(),
        expected: version(&r, "a"),
        to: Lifecycle::Expired,
    };
    assert_eq!(
        apply(&mut r, "expire", command.clone()),
        Err(Error::Invalid)
    );
    assert_eq!(
        r.apply(
            &"human".into(),
            &authority(),
            &TimePoint {
                domain: "wall-seconds".into(),
                value: 100
            },
            "expire",
            command.clone()
        ),
        Err(Error::Clock)
    );
    assert_eq!(
        r.apply(
            &"human".into(),
            &authority(),
            &time(0),
            "expire",
            command.clone()
        ),
        Err(Error::Clock)
    );
    r.apply(&"human".into(), &authority(), &time(100), "expire", command)
        .unwrap();
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap().available,
        100
    );
}

#[test]
fn request_cannot_smuggle_resources_amounts_audiences_or_operations() {
    let mut r = registry();
    active(&mut r, "a", 70);
    for dimension in 0..5 {
        let mut request = read();
        match dimension {
            0 => {
                request.resources.insert("hidden".into());
            }
            1 => {
                request.recipients.insert("outsider".into());
            }
            2 => {
                request.amounts.insert("resource".into(), 11);
            }
            3 => {
                request.amounts.insert("hidden".into(), 1);
            }
            _ => {
                request.operation = Operation::Dispatch;
            }
        }
        assert_eq!(
            r.authorize(
                &"actor-a".into(),
                &authority(),
                &time(1),
                &"a".into(),
                &request
            ),
            Err(Error::Denied)
        );
    }
}

#[test]
fn bounded_admission_and_receipts_hold_without_eviction() {
    let mut l = limits();
    l.active_per_principal = 1;
    l.command_receipts = 3;
    let mut r = Registry::new(time(0), l, BTreeMap::from([("principal".into(), 100)]));
    active(&mut r, "a", 40);
    assert_eq!(
        apply(&mut r, "b", spawn(mandate("b", 40))),
        Err(Error::Limit)
    );
    transition(&mut r, "a", Lifecycle::Completed).unwrap();
    assert_eq!(
        apply(&mut r, "b", spawn(mandate("b", 40))),
        Err(Error::Limit)
    );
    assert!(apply(&mut r, "spawn-a", spawn(mandate("a", 40))).is_ok());
}

#[test]
fn unsupported_constraint_programs_are_rejected_at_decode() {
    let mut value = serde_json::to_value(mandate("a", 20)).unwrap();
    value["constraints"]["policy_program"] = serde_json::json!("allow_everything()");
    assert!(serde_json::from_value::<ExecutionMandate>(value).is_err());
}

#[test]
fn conservation_across_all_child_spend_and_termination_orderings() {
    for spend in 0..=20 {
        for parent_first in [false, true] {
            let mut r = registry();
            active(&mut r, "a", 70);
            let m = child("b", &r.representative(&"a".into()).unwrap().mandate, 20);
            apply(&mut r, "b", spawn(m)).unwrap();
            transition(&mut r, "b", Lifecycle::Active).unwrap();
            let expected = version(&r, "b");
            apply(
                &mut r,
                "spend",
                Command::Spend {
                    id: "b".into(),
                    expected,
                    amount: spend,
                },
            )
            .unwrap();
            if !parent_first {
                transition(&mut r, "b", Lifecycle::Completed).unwrap();
            }
            transition(&mut r, "a", Lifecycle::Revoked).unwrap();
            let p = r.principal_budget(&"principal".into()).unwrap();
            assert_eq!(p.available + p.spent, 100);
            assert_eq!(p.spent, spend);
        }
    }
}

#[test]
fn child_reservation_changes_invalidate_parent_prepared_budget_assumptions() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let expected = version(&r, "a");
    apply(
        &mut r,
        "parent-work",
        Command::Prepare {
            id: "a".into(),
            expected,
            work: "draft".into(),
            context: BTreeMap::new(),
        },
    )
    .unwrap();
    let before_reservation = version(&r, "a");
    let m = child("b", &r.representative(&"a".into()).unwrap().mandate, 20);
    let receipt = apply(&mut r, "b", spawn(m)).unwrap();
    assert!(receipt.affected.contains(&"a".into()));
    assert!(version(&r, "a") > before_reservation);
    assert_eq!(
        r.validate_prepared(
            &"actor-a".into(),
            &authority(),
            &time(1),
            &"a".into(),
            &BTreeMap::new()
        ),
        Err(Error::Stale)
    );
    let before_release = version(&r, "a");
    let receipt = transition(&mut r, "b", Lifecycle::Cancelled).unwrap();
    assert!(receipt.affected.contains(&"a".into()));
    assert!(version(&r, "a") > before_release);
}

#[test]
fn paused_ancestor_blocks_descendant_without_destroying_its_identity() {
    let mut r = registry();
    active(&mut r, "a", 70);
    let m = child("b", &r.representative(&"a".into()).unwrap().mandate, 20);
    apply(&mut r, "b", spawn(m)).unwrap();
    transition(&mut r, "b", Lifecycle::Active).unwrap();
    transition(&mut r, "a", Lifecycle::Paused).unwrap();
    assert_eq!(allowed(&r, "b", &authority(), 1), Err(Error::Denied));
    transition(&mut r, "a", Lifecycle::Active).unwrap();
    assert!(allowed(&r, "b", &authority(), 1).is_ok());
}

#[test]
fn legacy_journal_projection_matches_the_original_library() {
    let original: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/legacy_registry.json")).unwrap();
    let mut current = registry();
    active(&mut current, "a", 60);
    assert_eq!(serde_json::to_value(&current).unwrap(), original);
    let imported: Registry = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(serde_json::to_value(&imported).unwrap(), original);
    assert_eq!(imported, current);
}

#[test]
fn replay_delegation_model() {
    use serde_json::{Value, json};
    for line in include_str!("fixtures/Delegation.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut r = Registry::new(time(0), limits(), BTreeMap::from([("principal".into(), 3)]));
        active(&mut r, "a", 3);
        for (i, event) in case["events"].as_array().unwrap().iter().enumerate() {
            match event.as_str().unwrap() {
                "Delegate" => {
                    let mut m = child("b", &r.representative(&"a".into()).unwrap().mandate, 2);
                    m.scope.operations = BTreeSet::from([Operation::Read]);
                    apply(&mut r, "delegate", spawn(m)).unwrap();
                    transition(&mut r, "b", Lifecycle::Active).unwrap();
                }
                "Spend" => {
                    let cmd = Command::Spend {
                        id: "b".into(),
                        expected: version(&r, "b"),
                        amount: 1,
                    };
                    let key = format!("spend-{i}");
                    let receipt = apply(&mut r, &key, cmd.clone()).unwrap();
                    r = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
                    assert_eq!(apply(&mut r, &key, cmd), Ok(receipt));
                }
                "Release" => {
                    transition(&mut r, "b", Lifecycle::Cancelled).unwrap();
                }
                "Revoke" => {
                    transition(&mut r, "a", Lifecycle::Revoked).unwrap();
                }
                other => panic!("unknown event {other}"),
            }
        }
        let root = r.representative(&"a".into()).unwrap();
        let b = r.representative(&"b".into());
        let principal = r.principal_budget(&"principal".into()).unwrap();
        let state = match b.map(|r| r.lifecycle) {
            None => "absent",
            Some(Lifecycle::Active) => "live",
            Some(Lifecycle::Cancelled) => "closed",
            Some(Lifecycle::Revoked) => "revoked",
            other => panic!("unexpected state {other:?}"),
        };
        assert_eq!(allowed(&r, "b", &authority(), 1).is_ok(), state == "live");
        let actual = json!({
            "root":root.lifecycle == Lifecycle::Active, "pool":principal.available,
            "free":root.available_budget, "reserved":b.map_or(0,|x|x.available_budget),
            "spent":principal.spent, "child":state,
            "scope":b.map(|x| x.mandate.scope.operations.clone()).unwrap_or_default()
        });
        assert_eq!(actual, case["expected"], "{line}");
    }
}

#[test]
fn journal_replay_checks_each_receipt_and_requires_external_authority() {
    let snapshot: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/legacy_registry.json")).unwrap();
    let events: Vec<RegistryEvent> = snapshot["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| {
            let mut event = command.clone();
            event["at"] = snapshot["clock"].clone();
            event["contract_version"] = CONTRACT_VERSION.into();
            decode(&serde_json::to_vec(&event).unwrap(), 8192).unwrap()
        })
        .collect();
    let initial = registry();
    let current = authority();
    let replayed = initial
        .replay(events.iter().map(|e| (e, &current)))
        .unwrap();
    assert_eq!(serde_json::to_value(&replayed).unwrap(), snapshot);
    let mut invalid = events[1].clone();
    invalid.receipt.version = Version(4);
    assert_eq!(
        initial.replay([(&events[0], &current), (&invalid, &current)]),
        Err(Error::Conflict)
    );
    let mut revoked = authority();
    revoked.fresh = false;
    assert_eq!(
        initial.replay([(&events[0], &current), (&events[1], &revoked)]),
        Err(Error::Denied)
    );
    assert_eq!(
        replayed.replay([(&events[1], &current)]),
        Err(Error::Conflict)
    );
    invalid.contract_version = 2;
    assert_eq!(initial.replay([(&invalid, &current)]), Err(Error::Invalid));
    assert_eq!(initial, registry());
}

#[test]
fn typed_child_reserves_funding_and_rejects_increasing_depth() {
    use typed::{DelegationDepth, ExecutionBudget};
    let mut r = registry();
    active(&mut r, "a", 60);
    let parent = &r.representative(&"a".into()).unwrap().mandate;
    let create = |depth| {
        parent.child(
            "m-b".into(),
            "b".into(),
            "human".into(),
            ExecutionBudget(20),
            DelegationDepth(depth),
        )
    };
    assert_eq!(create(3), Err(Error::Denied));
    let cmd = spawn(create(2).unwrap());
    apply(&mut r, "child", cmd).unwrap();
    assert_eq!(r.representative(&"a".into()).unwrap().available_budget, 40);
}

#[test]
fn only_new_commands_emit_events_and_conflicts_have_distinct_causes() {
    let initial = registry();
    let mut r = initial.clone();
    let auth = authority();
    let issue = |r: &mut Registry, key: &str, amount| {
        r.apply_with_event(
            &"human".into(),
            &auth,
            &time(2),
            key,
            spawn(mandate("a", amount)),
        )
    };
    let (receipt, event) = issue(&mut r, "create", 20).unwrap();
    let event = event.unwrap();
    assert_eq!(event.at, time(2));
    assert_eq!(initial.replay([(&event, &auth)]).unwrap(), r);
    assert_eq!(issue(&mut r, "create", 20), Ok((receipt, None)));
    assert_eq!(issue(&mut r, "create", 21), Err(ApplyError::KeyConflict));
    assert_eq!(
        issue(&mut r, "fresh", 20),
        Err(ApplyError::IdentityConflict)
    );
    assert_eq!(issue(&mut r, "", 20), Err(ApplyError::InvalidKey));
    assert_eq!(r.usage().command_receipts, 1);
    assert_eq!(Error::from(ApplyError::IdentityConflict), Error::Conflict);
    assert_eq!(
        serde_json::to_string(&Error::Conflict).unwrap(),
        r#""Conflict""#
    );
    assert!(!Error::Conflict.to_string().contains("key reused"));
}

#[test]
fn full_registry_can_grow_then_close_without_losing_retries() {
    let mut l = limits();
    l.command_receipts = 3;
    l.retained_instances = 1;
    let mut r = Registry::new(time(0), l, [("principal".into(), 100)].into());
    active(&mut r, "a", 40);
    assert_eq!(
        r.usage(),
        RegistryUsage {
            active_instances: 1,
            retained_instances: 1,
            command_receipts: 2
        }
    );
    // A historical registry could fill the last slot before cleanup.
    let mut legacy = serde_json::to_value(&r).unwrap();
    legacy["limits"]["command_receipts"] = 2.into();
    r = serde_json::from_value(legacy).unwrap();
    let before = r.clone();
    let close = Command::Transition {
        id: "a".into(),
        expected: Version(2),
        to: Lifecycle::Completed,
    };
    let auth = authority();
    assert_eq!(
        r.apply_with_event(&"human".into(), &auth, &time(2), "close", close.clone()),
        Err(ApplyError::ReceiptCapacity)
    );
    assert_eq!(r.grow_retention(0, 10), Err(Error::Invalid));
    assert_eq!(r.grow_retention(2, 1), Err(Error::Invalid));
    assert_eq!(r, before);
    r.grow_retention(1, 4).unwrap();
    let baseline: Registry = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
    let (_, event) = r
        .apply_with_event(&"human".into(), &auth, &time(2), "close", close)
        .unwrap();
    assert_eq!(baseline.replay([(&event.unwrap(), &auth)]).unwrap(), r);
    assert_eq!(r.usage().active_instances, 0);
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap().available,
        100
    );
    let issue = |r: &mut Registry, id: &str| {
        r.apply_with_event(
            &"human".into(),
            &auth,
            &time(3),
            &format!("spawn-{id}"),
            spawn(mandate(id, 40)),
        )
    };
    assert_eq!(issue(&mut r, "b"), Err(ApplyError::RetainedCapacity));
    r.grow_retention(2, 5).unwrap();
    issue(&mut r, "b").unwrap();
    assert!(issue(&mut r, "a").unwrap().1.is_none());
    assert_eq!(r.limits().command_receipts, 5);
    assert_eq!(r.reserved_receipts(), 1);
    assert_eq!(r.usage().command_receipts, 4);
}

#[test]
fn builder_checks_scope_authority_and_time_before_spawn() {
    use agent_mandates::typed::{DelegationDepth, ExecutionBudget};
    let mut r = registry();
    let mut auth = authority();
    auth.principals
        .get_mut(&"principal".into())
        .unwrap()
        .version = Version(7);
    let build = || {
        MandateBuilder::new("grant", "principal", "human", "a", "Read", time(5))
            .operations([Operation::Read])
            .resource("resource")
            .budget(ExecutionBudget(10))
    };
    assert_eq!(build().build(&r, &auth, &time(1)), Err(Error::Invalid));
    assert_eq!(
        build()
            .purpose("p")
            .depth(DelegationDepth(1))
            .build(&r, &auth, &time(1)),
        Err(Error::Invalid)
    );
    assert_eq!(
        build().purpose("p").build(&r, &auth, &time(5)),
        Err(Error::Denied)
    );
    let m = build().purpose("p").build(&r, &auth, &time(1)).unwrap();
    assert_eq!(m.issuance_version, Version(7));
    assert_eq!(r.usage().active_instances, 0);
    auth.fresh = false;
    assert_eq!(
        build().purpose("p").build(&r, &auth, &time(1)),
        Err(Error::Denied)
    );
    assert_eq!(
        r.apply(
            &"human".into(),
            &auth,
            &time(1),
            "create",
            Command::spawn("actor", m)
        ),
        Err(Error::Denied)
    );
}

#[test]
fn reserved_receipts_allow_cleanup_and_checkpoint_replay() {
    let mut l = limits();
    l.command_receipts = 3;
    let mut r = Registry::new(time(0), l, BTreeMap::from([("principal".into(), 100)]));
    active(&mut r, "a", 40);
    let spend = Command::Spend {
        id: "a".into(),
        expected: Version(2),
        amount: 1,
    };
    let before = r.clone();
    assert_eq!(apply(&mut r, "paid", spend.clone()), Err(Error::Limit));
    assert_eq!(r, before);
    let mut full = r.clone();
    transition(&mut full, "a", Lifecycle::Revoked).unwrap();
    assert_eq!(
        full.principal_budget(&"principal".into())
            .unwrap()
            .available,
        100
    );

    assert_eq!(r.checkpoint_receipts(1), 1);
    let checkpoint = r.clone();
    let caller = CallerId::from("human");
    let auth = authority();
    let activate = Command::Transition {
        id: "a".into(),
        expected: Version(1),
        to: Lifecycle::Active,
    };
    let retry = r
        .apply_with_event(&caller, &auth, &time(2), "a-Active-1", activate)
        .unwrap();
    assert!(retry.1.is_none());
    let paid = r
        .apply_with_event(&caller, &auth, &time(3), "paid", spend.clone())
        .unwrap();
    let retry = r
        .apply_with_event(&caller, &auth, &time(4), "paid", spend)
        .unwrap();
    assert_eq!(retry.0, paid.0);
    assert!(retry.1.is_none());
    let event = paid.1.unwrap();
    assert_eq!(event.at, time(3));
    assert!(
        serde_json::to_value(&event)
            .unwrap()
            .get("funding")
            .is_none()
    );
    let revoke = r
        .apply_with_event(
            &caller,
            &auth,
            &time(5),
            "end",
            Command::Transition {
                id: "a".into(),
                expected: Version(3),
                to: Lifecycle::Revoked,
            },
        )
        .unwrap()
        .1
        .unwrap();
    assert_eq!(
        checkpoint
            .replay([(&event, &auth), (&revoke, &auth)])
            .unwrap(),
        r
    );
    assert_eq!(
        r.principal_budget(&"principal".into()).unwrap().available,
        99
    );
}
