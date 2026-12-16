//! Publish a governed quote, disclose it, and read the recipient's projection.
mod shared;
use agent_mandates::*;

fn main() -> Result<(), Error> {
    let now = TimePoint::new("ticks", 1);
    let (registry, authority, mut info) = shared::setup(&now)?;
    let gate = InformationGate {
        registry: &registry,
        authority: &authority,
        now: &now,
    };
    let quote = shared::publish(&mut info, &gate, "Price is 90 units".into())?;
    info.send(
        &gate,
        &"seller-actor".into(),
        "send-quote",
        SendMessage {
            id: "quote-message".into(),
            sender: "seller".into(),
            recipients: ["buyer".into()].into(),
            resource: "quotes".into(),
            purpose: "trade".into(),
            route: MessageRoute::SharedContribution,
            content: OutboundContent::Source(quote),
        },
    )?;
    let inbox = info.inbox(
        &gate,
        &"buyer-actor".into(),
        &"buyer".into(),
        &"trade".into(),
    )?;
    let delivery = inbox.first().ok_or(Error::Invalid)?;
    assert_eq!(delivery.text, "Price is 90 units");
    println!("Buyer received {}", delivery.text);
    Ok(())
}
