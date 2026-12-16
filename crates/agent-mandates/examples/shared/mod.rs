//! Synthetic host for the disclosure and negotiation examples.
use agent_mandates::*;
use std::collections::BTreeSet;

pub fn pin(id: &str) -> Pin {
    Pin {
        id: id.into(),
        version: Version(1),
    }
}

pub fn setup(now: &TimePoint) -> Result<(Registry, AuthoritySnapshot, InformationSpace), Error> {
    let parties = BTreeSet::from([PrincipalRef::from("buyer"), PrincipalRef::from("seller")]);
    let authority = AuthoritySnapshot {
        fresh: true,
        principals: parties
            .iter()
            .map(|p| {
                (
                    p.clone(),
                    IssuanceAuthority {
                        version: Version(1),
                        issuers: [CallerId(format!("{}-manager", p.0))].into(),
                    },
                )
            })
            .collect(),
    };
    let mut registry = Registry::new(
        now.clone(),
        Limits::small(),
        parties.iter().map(|p| (p.clone(), 100)).collect(),
    );
    for party in &parties {
        let id = party.0.as_str();
        let issuer = CallerId(format!("{id}-manager"));
        let mandate = MandateBuilder::new(
            id,
            party.clone(),
            issuer.clone(),
            id,
            "Negotiate prices",
            TimePoint::new("ticks", 100),
        )
        .operations([
            Operation::Invite,
            Operation::Join,
            Operation::Read,
            Operation::Disclose,
            Operation::Contribute,
            Operation::Propose,
            Operation::Accept,
        ])
        .resource("quotes")
        .purpose("trade")
        .recipient("buyer")
        .recipient("seller")
        .build(&registry, &authority, now)?;
        let receipt = registry.apply(
            &issuer,
            &authority,
            now,
            "spawn",
            Command::spawn(CallerId(format!("{id}-actor")), mandate),
        )?;
        registry.apply(
            &issuer,
            &authority,
            now,
            "activate",
            receipt.transition(Lifecycle::Active),
        )?;
    }
    let mut info = InformationSpace::new(
        now.clone(),
        InformationLimits {
            sources: 16,
            versions_per_source: 4,
            policies: 4,
            context_sources: 8,
            context_bytes: 8192,
            text_bytes: 4096,
            selector_entries: 16,
            receipts: 64,
            subscriptions: 8,
            messages: 32,
            mailbox_pending: 16,
            reviews: 8,
        },
    );
    let gate = InformationGate {
        registry: &registry,
        authority: &authority,
        now,
    };
    info.put_policy(
        &gate,
        &"seller-manager".into(),
        "policy",
        InformationPolicy {
            pin: pin("prices"),
            owner: "seller".into(),
            readers: Readers::Principals(parties.clone()),
            purposes: ["trade".into()].into(),
            disclose_to: parties,
        },
    )?;
    Ok((registry, authority, info))
}

pub fn publish(
    info: &mut InformationSpace,
    gate: &InformationGate<'_>,
    text: String,
) -> Result<Pin, Error> {
    let receipt = info.put_source(
        gate,
        &"seller-manager".into(),
        "publish",
        SourceWrite {
            pin: pin("quote"),
            resource: "quotes".into(),
            policy: "prices".into(),
            text,
            dependencies: vec![],
            kind: EvidenceKind::Assertion,
        },
    )?;
    Ok(receipt.object)
}
