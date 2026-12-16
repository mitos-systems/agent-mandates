//! An issuer funds a desk. The desk delegates a narrower read-only assignment.
//! All identities and time values here come from a synthetic host.
use agent_mandates::{typed::*, *};
use std::collections::{BTreeMap, BTreeSet};

fn main() -> Result<(), Error> {
    let now = TimePoint {
        domain: "ticks".into(),
        value: 1,
    };
    let owner: PrincipalRef = "company".into();
    let issuer: CallerId = "manager".into();
    let authority = AuthoritySnapshot {
        fresh: true,
        principals: BTreeMap::from([(
            owner.clone(),
            IssuanceAuthority {
                version: Version(1),
                issuers: BTreeSet::from([issuer.clone()]),
            },
        )]),
    };
    let mut registry = Registry::new(
        now.clone(),
        Limits {
            active_instances: 2,
            active_per_principal: 2,
            retained_instances: 2,
            command_receipts: 10,
            delegation_depth: 1,
            context_refs: 8,
            text_bytes: 256,
            scope_entries: 8,
        },
        BTreeMap::from([(owner.clone(), 100)]),
    );
    let desk = ExecutionMandate {
        id: "desk-grant".into(),
        version: Version(1),
        issuer: issuer.clone(),
        principal: owner,
        representative: "desk".into(),
        objective: "Evaluate supplier quotes".into(),
        scope: Scope {
            operations: BTreeSet::from([Operation::Read, Operation::Propose, Operation::Delegate]),
            resources: BTreeSet::from(["quotes".into()]),
            recipients: BTreeSet::new(),
            purposes: BTreeSet::from(["evaluate".into()]),
        },
        constraints: AuthorityConstraints {
            not_before: 0,
            amount_ceilings: BTreeMap::new(),
            approval_required: BTreeSet::new(),
        },
        expires_at: TimePoint {
            value: 10,
            ..now.clone()
        },
        parent: None,
        issuance_version: Version(1),
        delegation_depth: 1,
        budget: 60,
    };
    let mut reader = desk.child(
        "read-grant".into(),
        "reader".into(),
        "desk-actor".into(),
        ExecutionBudget(15),
        DelegationDepth(0),
    )?;
    reader.scope.operations = BTreeSet::from([Operation::Read]);
    for (mandate, actor) in [(desk, "desk-actor"), (reader, "reader-actor")] {
        let caller = mandate.issuer.clone();
        let receipt = registry.apply(
            &caller,
            &authority,
            &now,
            actor,
            Command::Spawn {
                actor: actor.into(),
                mandate: Box::new(mandate),
            },
        )?;
        registry.apply(
            &issuer,
            &authority,
            &now,
            actor,
            Command::Transition {
                id: receipt.representative,
                expected: receipt.version,
                to: Lifecycle::Active,
            },
        )?;
    }
    let request = AccessRequest {
        operation: Operation::Read,
        resources: BTreeSet::from(["quotes".into()]),
        recipients: BTreeSet::new(),
        purpose: "evaluate".into(),
        amounts: BTreeMap::new(),
    };
    let chain = registry.authorize(
        &"reader-actor".into(),
        &authority,
        &now,
        &"reader".into(),
        &request,
    )?;
    assert_eq!(chain.len(), 2);
    let denied = AccessRequest {
        operation: Operation::Propose,
        ..request
    };
    assert_eq!(
        registry.authorize(
            &"reader-actor".into(),
            &authority,
            &now,
            &"reader".into(),
            &denied
        ),
        Err(Error::Denied)
    );
    let remaining = registry
        .representative(&"desk".into())
        .ok_or(Error::Invalid)?
        .available_budget;
    assert_eq!(remaining, 45);
    println!("Reader can inspect quotes. Desk retains {remaining} work units.");
    Ok(())
}
