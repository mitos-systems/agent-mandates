use agent_mandates::*;
use std::collections::{BTreeMap, BTreeSet};

pub fn time(value: u64) -> TimePoint {
    TimePoint {
        domain: "ticks".into(),
        value,
    }
}
pub fn pin(id: &str) -> Pin {
    Pin {
        id: id.into(),
        version: Version(1),
    }
}
pub fn human() -> AuthenticatedHuman {
    AuthenticatedHuman {
        principal: "owner".into(),
        caller: "human".into(),
    }
}

#[derive(Clone)]
pub struct Policy(pub EffectTerms);
impl EffectPolicy for Policy {
    fn resolve(
        &self,
        representative: &RepresentativeId,
        basis: &Pin,
    ) -> Result<EffectTerms, Error> {
        if *basis != self.0.basis {
            return Err(Error::Stale);
        }
        let mut terms = self.0.clone();
        terms.representative = representative.clone();
        Ok(terms)
    }
}

pub fn fixture(approval: bool) -> (Registry, AuthoritySnapshot, EffectBook, Policy) {
    let authority = AuthoritySnapshot {
        fresh: true,
        principals: BTreeMap::from([(
            "owner".into(),
            IssuanceAuthority {
                version: Version(1),
                issuers: BTreeSet::from(["human".into()]),
            },
        )]),
    };
    let mut registry = Registry::new(
        time(0),
        Limits {
            active_instances: 8,
            active_per_principal: 8,
            retained_instances: 16,
            command_receipts: 100,
            delegation_depth: 2,
            context_refs: 16,
            text_bytes: 4096,
            scope_entries: 32,
        },
        BTreeMap::from([("owner".into(), 100)]),
    );
    for id in ["a", "b"] {
        let mandate = ExecutionMandate {
            id: MandateId(format!("mandate-{id}")),
            version: Version(1),
            issuer: "human".into(),
            principal: "owner".into(),
            representative: id.into(),
            objective: "Deliver the approved local commitment".into(),
            scope: Scope {
                operations: BTreeSet::from([
                    Operation::Read,
                    Operation::Commit,
                    Operation::Dispatch,
                    Operation::Delegate,
                ]),
                resources: BTreeSet::from(["slots".into(), "credits".into()]),
                recipients: BTreeSet::from(["recipient".into()]),
                purposes: BTreeSet::from(["deliver".into()]),
            },
            constraints: AuthorityConstraints {
                not_before: 0,
                amount_ceilings: BTreeMap::from([("slots".into(), 5)]),
                approval_required: if approval {
                    BTreeSet::from([Operation::Commit, Operation::Dispatch])
                } else {
                    BTreeSet::new()
                },
            },
            expires_at: time(100),
            parent: None,
            issuance_version: Version(1),
            delegation_depth: 2,
            budget: 25,
        };
        registry
            .apply(
                &"human".into(),
                &authority,
                &time(1),
                &format!("spawn-{id}"),
                Command::Spawn {
                    actor: CallerId(format!("agent-{id}")),
                    mandate: Box::new(mandate),
                },
            )
            .unwrap();
        let expected = registry.representative(&id.into()).unwrap().version;
        registry
            .apply(
                &"human".into(),
                &authority,
                &time(1),
                &format!("activate-{id}"),
                Command::Transition {
                    id: id.into(),
                    expected,
                    to: Lifecycle::Active,
                },
            )
            .unwrap();
    }
    let effects = EffectBook::new(
        time(0),
        16,
        4096,
        BTreeMap::from([(
            "owner".into(),
            BTreeMap::from([("slots".into(), 5), ("credits".into(), 10)]),
        )]),
    );
    let policy = Policy(EffectTerms {
        basis: pin("decision"),
        policy: pin("execution-policy"),
        representative: "a".into(),
        resources: BTreeSet::from(["slots".into()]),
        recipients: BTreeSet::from(["recipient".into()]),
        purpose: "deliver".into(),
        amounts: BTreeMap::from([("slots".into(), 3)]),
        dependencies: vec![pin("evidence")],
        connector: pin("fake"),
        payload_version: pin("exact-payload"),
        payload: "Exactly reviewed payload".into(),
        expires_at: time(90),
    });
    (registry, authority, effects, policy)
}
