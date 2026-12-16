//! Both parties accept the same proposal. Agreement alone reserves no resources.
mod shared;
use agent_mandates::*;
use shared::pin;

fn request(party: &str, command: ExchangeCommand) -> ExchangeRequest {
    // The shared host issued each party a mandate named for that party.
    ExchangeRequest {
        session: "trade-1".into(),
        representative: party.into(),
        mandate: MandateBinding {
            id: party.into(),
            version: Version(1),
        },
        command,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = TimePoint::new("ticks", 1);
    let (registry, authority, mut info) = shared::setup(&now)?;
    let gate = InformationGate {
        registry: &registry,
        authority: &authority,
        now: &now,
    };
    let mut book = ExchangeBook::new(
        now.clone(),
        ExchangeLimits {
            sessions: 4,
            receipts: 64,
            participants: 2,
            objects: 8,
            text_bytes: 4096,
            dependencies: 8,
        },
    );
    let opened = book.open(
        &mut info,
        &gate,
        &"seller-manager".into(),
        "open",
        OpenExchange {
            id: "trade-1".into(),
            case: pin("purchase"),
            owner: "seller".into(),
            creator: "seller".into(),
            participants: ["seller".into(), "buyer".into()].into(),
            profile: ExchangeProfile::Bilateral,
            resource: "quotes".into(),
            purpose: "trade".into(),
            policy: pin("prices"),
            expires_at: TimePoint::new("ticks", 50),
            limits: SessionLimits {
                messages: 16,
                spend: 50,
                query_count: 2,
                queued: 16,
                context_bytes: 8192,
                retries: 2,
                backoff: 1,
                no_progress: 3,
            },
        },
    )?;
    let joined = book.apply(
        &mut info,
        &gate,
        &"buyer-actor".into(),
        "join",
        request(
            "buyer",
            ExchangeCommand::Join {
                expected: opened.session.version,
            },
        ),
    )?;
    let terms = OfferTerms {
        schema: pin("price-schema"),
        terms: [("price".into(), TermValue::Integer(90))].into(),
        commitment_class: "exploratory".into(),
        commitments: Default::default(),
    };
    let quote = shared::publish(&mut info, &gate, serde_json::to_string(&terms)?)?;
    let mut receipt = book.apply(
        &mut info,
        &gate,
        &"seller-actor".into(),
        "offer",
        request(
            "seller",
            ExchangeCommand::Propose {
                expected: joined.session.version,
                counter: false,
                terms,
                expires_at: TimePoint::new("ticks", 40),
                dependencies: vec![],
                disclosure: OutboundContent::Source(quote),
            },
        ),
    )?;
    let proposal = receipt.object.clone().ok_or(Error::Invalid)?;
    for party in ["seller", "buyer"] {
        receipt = book.apply(
            &mut info,
            &gate,
            &CallerId(format!("{party}-actor")),
            "accept",
            request(
                party,
                ExchangeCommand::Accept {
                    expected: receipt.session.version,
                    proposal: proposal.clone(),
                },
            ),
        )?;
    }
    assert!(receipt.agreement.is_some());
    println!("Both parties accepted the same quote.");
    Ok(())
}
