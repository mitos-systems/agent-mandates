//! Simulate a connector timeout followed by a successful lookup.
use agent_mandates::{
    ActionState, DeliveryObservation, DeliveryOutcome, EffectBook, EffectGate, EffectPolicy,
    EffectTerms, Pin, RepresentativeId, prelude::*,
};

fn pin(id: &str) -> Pin {
    Pin {
        id: id.into(),
        version: Version(1),
    }
}

// Synthetic host with a single fixed decision. A real resolver rechecks the
// decision, evidence, disclosure and current policy on every call.
struct Policy;
impl EffectPolicy for Policy {
    fn resolve(
        &self,
        representative: &RepresentativeId,
        basis: &Pin,
    ) -> Result<EffectTerms, Error> {
        if representative != &"desk".into() || basis != &pin("decision") {
            return Err(Error::Denied);
        }
        Ok(EffectTerms {
            basis: basis.clone(),
            policy: pin("policy"),
            representative: representative.clone(),
            resources: ["slots".into()].into(),
            recipients: ["supplier".into()].into(),
            purpose: "book".into(),
            amounts: [("slots".into(), 1)].into(),
            dependencies: vec![],
            connector: pin("mock"),
            payload_version: pin("payload"),
            payload: "Book one slot".into(),
            expires_at: TimePoint::new("ticks", 9),
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = TimePoint::new("ticks", 1);
    let authority = AuthoritySnapshot::fresh_single("company", "manager", Version(1));
    let mut registry = Registry::new(
        now.clone(),
        Limits::small(),
        [("company".into(), 100)].into(),
    );
    let actor = CallerId::from("desk-actor");
    let issuer = CallerId::from("manager");
    let mandate = MandateBuilder::new(
        "grant",
        "company",
        issuer.clone(),
        "desk",
        "Book slots",
        TimePoint::new("ticks", 10),
    )
    .operations([Operation::Commit, Operation::Dispatch])
    .resource("slots")
    .recipient("supplier")
    .purpose("book")
    .build(&registry, &authority, &now)?;
    let receipt = registry.apply(
        &issuer,
        &authority,
        &now,
        "spawn",
        Command::spawn(actor.clone(), mandate),
    )?;
    registry.apply(
        &issuer,
        &authority,
        &now,
        "activate",
        receipt.transition(Lifecycle::Active),
    )?;
    let gate = EffectGate {
        registry: &registry,
        authority: &authority,
        now: &now,
        policy: &Policy,
    };
    let mut book = EffectBook::new(
        now.clone(),
        8,
        4096,
        [("company".into(), [("slots".into(), 2)].into())].into(),
    );
    let plan = book.plan(&gate, &actor, &"desk".into(), "booking", &pin("decision"))?;
    let reserved = book.commit(&gate, &actor, &plan.action.pin)?;
    // Persist the reservation and outbox atomically, then persist dispatch intent.
    let intent = book.begin_dispatch(&gate, &actor, &reserved.action.pin)?;
    let snapshot = serde_json::to_vec(&book)?;
    // Under the host's authority lock, validate and send once using this key.
    let action = book.validate_dispatch(&gate, &actor, &intent.action.pin)?;
    let observation = DeliveryObservation {
        connector: action.terms.connector,
        dispatch_key: action.action.dispatch_key,
        outcome: DeliveryOutcome::Unknown,
    };
    // Recover from persisted intent after a timeout. Look up the original key.
    let mut recovered: EffectBook = serde_json::from_slice(&snapshot)?;
    let pending = recovered.observe(&now, &intent.action.pin, observation.clone())?;
    let done = recovered.observe(
        &now,
        &pending.action.pin,
        DeliveryObservation {
            outcome: DeliveryOutcome::Succeeded {
                receipt: pin("booking-receipt"),
            },
            ..observation
        },
    )?;
    assert_eq!(done.action.state, ActionState::Succeeded);
    println!("Booking reconciled without a second dispatch.");
    Ok(())
}
