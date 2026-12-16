//! Simulate durable event storage and a retry after a lost response.
use agent_mandates::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = TimePoint::new("ticks", 1);
    let auth = AuthoritySnapshot::fresh_single("company", "manager", Version(1));
    let baseline = Registry::new(
        now.clone(),
        Limits::small(),
        [("company".into(), 100)].into(),
    );
    let mut live = baseline.clone();
    let mandate = MandateBuilder::new(
        "grant",
        "company",
        "manager",
        "desk",
        "Review quotes",
        TimePoint::new("ticks", 10),
    )
    .operations([Operation::Read])
    .resource("quotes")
    .purpose("evaluate")
    .budget(ExecutionBudget(60))
    .build(&live, &auth, &now)?;
    let command = Command::spawn("desk-actor", mandate);
    let mut journal = Vec::new();
    for _ in 0..2 {
        let (_, event) =
            live.apply_with_event(&"manager".into(), &auth, &now, "issue", command.clone())?;
        // Persist the updated registry and new event in a single host transaction.
        if let Some(event) = event {
            journal.push(serde_json::to_vec(&event)?);
        }
    }
    assert_eq!(journal.len(), 1);
    let event: RegistryEvent = serde_json::from_slice(&journal[0])?;
    // Supply the independently retained authority as it was at event time.
    let restored = baseline.replay([(&event, &auth)])?;
    assert_eq!(restored, live);
    println!("One journal event restored both the mandate and its retry receipt.");
    Ok(())
}
