//! An issuer funds a desk. The desk delegates a narrower read-only assignment.
//! All identities and time values here come from a synthetic host.
use agent_mandates::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

fn main() -> Result<(), Error> {
    let now = TimePoint::new("ticks", 1);
    let issuer = CallerId::from("manager");
    let authority = AuthoritySnapshot::fresh_single("company", issuer.clone(), Version(1));
    let mut registry = Registry::new(
        now.clone(),
        Limits::small(),
        [("company".into(), 100)].into(),
    );
    let desk = MandateBuilder::new(
        "desk-grant",
        "company",
        issuer.clone(),
        "desk",
        "Evaluate supplier quotes",
        TimePoint::new("ticks", 10),
    )
    .operations([Operation::Read, Operation::Propose, Operation::Delegate])
    .resource("quotes")
    .purpose("evaluate")
    .depth(DelegationDepth(1))
    .budget(ExecutionBudget(60))
    .build(&registry, &authority, &now)?;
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
            Command::spawn(actor, mandate),
        )?;
        registry.apply(
            &issuer,
            &authority,
            &now,
            actor,
            receipt.transition(Lifecycle::Active),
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
