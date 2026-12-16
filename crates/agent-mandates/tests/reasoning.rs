use agent_mandates::*;
use std::collections::BTreeSet;

fn pin(id: &str, version: u64) -> Pin {
    Pin {
        id: id.into(),
        version: Version(version),
    }
}
fn time(value: u64) -> TimePoint {
    TimePoint {
        domain: "ticks".into(),
        value,
    }
}
fn window(start: u64, end: u64) -> TimeWindow {
    TimeWindow {
        start: time(start),
        end: time(end),
    }
}
fn amount(minimum: i64, maximum: i64) -> Quantity {
    Quantity {
        minimum,
        maximum,
        unit: "worker slots".into(),
    }
}
fn snapshot() -> CapacitySnapshot {
    CapacitySnapshot {
        version: Version(1),
        fresh: true,
        bands: vec![CapacityBand {
            resource: "team".into(),
            window: window(0, 20),
            amount: amount(10, 10),
            evidence: pin("capacity", 1),
            certainty: CapacityCertainty::Confirmed,
        }],
        commitments: vec![CapacityCommitment {
            pin: pin("existing", 1),
            principal: "a".into(),
            kind: AllocationKind::Allocation,
            resource: "team".into(),
            window: window(0, 10),
            amount: amount(6, 6),
        }],
    }
}
fn demand(id: &str, minimum: i64, maximum: i64, start: u64, end: u64) -> OptionDemand {
    OptionDemand {
        option: CaseOptionRef {
            case: pin(id, 1),
            option: pin("option", 1),
        },
        principal: "a".into(),
        resources: vec![ResourceUse {
            resource: "team".into(),
            amount: Some(amount(minimum, maximum)),
            window: window(start, end),
            reservation: None,
        }],
    }
}

#[test]
fn cross_case_contention_and_half_open_windows() {
    let s = snapshot();
    let a = demand("case-a-option", 3, 3, 0, 10);
    let b = demand("case-b-option", 2, 2, 5, 15);
    assert_eq!(
        analyze_capacity(&s, std::slice::from_ref(&a))
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Fits
    );
    let r = analyze_capacity(&s, &[a, b]).unwrap();
    assert_eq!(
        r.slices
            .iter()
            .map(|s| (s.window.clone(), s.finding.clone()))
            .collect::<Vec<_>>(),
        vec![
            (window(0, 5), CapacityFinding::Fits),
            (
                window(5, 10),
                CapacityFinding::OverCapacity {
                    minimum_shortfall: 1
                }
            ),
            (window(10, 15), CapacityFinding::Fits),
        ]
    );
    assert_eq!(r.slices[1].options.len(), 2);
}

#[test]
fn ranges_estimates_and_missing_values_never_invent_certainty() {
    let mut s = snapshot();
    assert_eq!(
        analyze_capacity(&s, &[demand("ranged", 3, 5, 0, 10)])
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Conditional
    );
    s.bands[0].certainty = CapacityCertainty::Estimated;
    assert_eq!(
        analyze_capacity(&s, &[demand("fits-estimate", 1, 1, 0, 10)])
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Conditional
    );
    let mut d = demand("missing", 1, 1, 0, 10);
    d.resources[0].amount = None;
    assert_eq!(
        analyze_capacity(&s, &[d]).unwrap().slices[0].finding,
        CapacityFinding::Unknown
    );
    s.fresh = false;
    assert_eq!(
        analyze_capacity(&s, &[demand("stale", 20, 20, 0, 10)])
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Unknown
    );
    s.fresh = true;
    s.bands.clear();
    assert_eq!(
        analyze_capacity(&s, &[demand("absent", 1, 1, 0, 10)])
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Unknown
    );
}

#[test]
fn reservations_are_counted_once_and_require_exact_ownership_and_terms() {
    let s = snapshot();
    let mut d = demand("reserved", 6, 6, 0, 10);
    d.resources[0].reservation = Some(pin("existing", 1));
    assert_eq!(
        analyze_capacity(&s, std::slice::from_ref(&d))
            .unwrap()
            .slices[0]
            .finding,
        CapacityFinding::Fits
    );
    d.principal = "b".into();
    assert_eq!(
        analyze_capacity(&s, std::slice::from_ref(&d)),
        Err(Error::Denied)
    );
    d.principal = "a".into();
    d.resources[0].window = window(0, 5);
    assert_eq!(
        analyze_capacity(&s, std::slice::from_ref(&d)),
        Err(Error::Denied)
    );
    d.resources[0].window = window(0, 10);
    let mut duplicate = d.clone();
    duplicate.option.case = pin("double-claim", 1);
    assert_eq!(analyze_capacity(&s, &[d, duplicate]), Err(Error::Denied));
}

#[test]
fn what_if_is_read_only_explicit_and_bound_to_capacity_version() {
    let s = snapshot();
    let before = s.clone();
    let scenario = CapacityScenario {
        capacity_assumptions: vec![],
        base_version: s.version,
        selected: vec![demand("new-project", 8, 8, 0, 10)],
        assumptions: vec![CommitmentAssumption {
            commitment: pin("existing", 1),
            moved_to: Some(window(10, 20)),
            explanation: "Delay existing project; its owner has not agreed".into(),
        }],
    };
    assert_eq!(
        analyze_capacity(&s, &scenario.selected).unwrap().slices[0].finding,
        CapacityFinding::OverCapacity {
            minimum_shortfall: 4
        }
    );
    let r = scenario.evaluate(&s).unwrap();
    assert_eq!(
        r.conditional_report.slices[0].finding,
        CapacityFinding::Conditional
    );
    assert_eq!(r.scenario.assumptions, scenario.assumptions);
    assert_eq!(s, before);
    let mut newer = s;
    newer.version = Version(2);
    assert_eq!(scenario.evaluate(&newer), Err(Error::Stale));
}

#[test]
fn invalid_units_windows_overflow_and_ambiguous_capacity_fail() {
    let mut s = snapshot();
    let mut d = demand("new", 1, 1, 0, 10);
    d.resources[0].amount.as_mut().unwrap().unit = "hours".into();
    assert_eq!(analyze_capacity(&s, &[d]), Err(Error::Invalid));
    assert_eq!(
        analyze_capacity(&s, &[demand("empty", 1, 1, 5, 5)]),
        Err(Error::Clock)
    );
    assert_eq!(
        analyze_capacity(&s, &[demand("overflow", i64::MAX, i64::MAX, 0, 10)]),
        Err(Error::Limit)
    );
    s.bands.push(s.bands[0].clone());
    assert_eq!(
        analyze_capacity(&s, &[demand("ambiguous", 1, 1, 0, 10)]),
        Err(Error::Invalid)
    );
}

fn put(
    graph: &mut DependencyGraph,
    id: &str,
    v: u64,
    deps: &[Pin],
    mode: InvalidationMode,
) -> DependencyChange {
    graph
        .put(
            pin(id, v),
            deps.iter().cloned().collect(),
            mode,
            BTreeSet::new(),
        )
        .unwrap()
}

#[test]
fn corrections_follow_derived_lineage_and_preserve_immutable_records() {
    let mut g = DependencyGraph::new(32);
    g.put(
        pin("deadline", 1),
        BTreeSet::new(),
        InvalidationMode::Recompute,
        BTreeSet::from(["Customer date is unconfirmed".into()]),
    )
    .unwrap();
    put(
        &mut g,
        "interpretation",
        1,
        &[pin("deadline", 1)],
        InvalidationMode::Recompute,
    );
    put(
        &mut g,
        "recommendation",
        1,
        &[pin("interpretation", 1)],
        InvalidationMode::Recompute,
    );
    put(
        &mut g,
        "historical-decision",
        1,
        &[pin("recommendation", 1)],
        InvalidationMode::ReviewOnly,
    );
    put(&mut g, "unrelated", 1, &[], InvalidationMode::Recompute);
    assert!(
        g.unresolved(&pin("recommendation", 1))
            .unwrap()
            .contains("Customer date is unconfirmed")
    );
    let change = put(&mut g, "deadline", 2, &[], InvalidationMode::Recompute);
    assert_eq!(
        change.stale,
        BTreeSet::from(["interpretation".into(), "recommendation".into()])
    );
    assert_eq!(
        change.review,
        BTreeSet::from(["historical-decision".into()])
    );
    assert!(g.current(&pin("unrelated", 1)));
    assert_eq!(
        g.head(&"historical-decision".into()).unwrap().pin,
        pin("historical-decision", 1)
    );
    assert_eq!(
        g.put(
            pin("historical-decision", 2),
            BTreeSet::new(),
            InvalidationMode::ReviewOnly,
            BTreeSet::new()
        ),
        Err(Error::Denied)
    );
    let restored: DependencyGraph =
        serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
    assert_eq!(g, restored);
}

#[test]
fn cycles_stale_inputs_and_revision_limits_leave_graph_unchanged() {
    let mut g = DependencyGraph::new(4);
    put(&mut g, "a", 1, &[], InvalidationMode::Recompute);
    put(
        &mut g,
        "copy",
        1,
        &[pin("a", 1)],
        InvalidationMode::Recompute,
    );
    let before = g.clone();
    assert_eq!(
        g.put(
            pin("a", 2),
            BTreeSet::from([pin("copy", 1)]),
            InvalidationMode::Recompute,
            BTreeSet::new()
        ),
        Err(Error::Invalid)
    );
    assert_eq!(g, before);
    put(&mut g, "a", 2, &[], InvalidationMode::Recompute);
    assert_eq!(
        g.put(
            pin("new", 1),
            BTreeSet::from([pin("copy", 1)]),
            InvalidationMode::Recompute,
            BTreeSet::new()
        ),
        Err(Error::Stale)
    );
    put(
        &mut g,
        "copy",
        2,
        &[pin("a", 2)],
        InvalidationMode::Recompute,
    );
    assert_eq!(
        g.put(
            pin("a", 3),
            BTreeSet::new(),
            InvalidationMode::Recompute,
            BTreeSet::new()
        ),
        Err(Error::Limit)
    );
    assert!(g.current(&pin("copy", 2)));
}

#[test]
fn hypothetical_capacity_retains_evidence_units_uncertainty_and_snapshot() {
    let s = snapshot();
    let before = s.clone();
    let assumption = CapacityAssumption {
        resource: "team".into(),
        window: window(0, 20),
        evidence: pin("capacity", 1),
        amount: amount(14, 14),
        explanation: "Assume four additional worker slots; owner has not committed them".into(),
    };
    let scenario = CapacityScenario {
        base_version: s.version,
        selected: vec![demand("new", 8, 8, 0, 10)],
        assumptions: vec![],
        capacity_assumptions: vec![assumption.clone()],
    };
    assert_eq!(
        analyze_capacity(&s, &scenario.selected).unwrap().slices[0].finding,
        CapacityFinding::OverCapacity {
            minimum_shortfall: 4
        }
    );
    let result = scenario.evaluate(&s).unwrap();
    assert_eq!(
        result.conditional_report.slices[0].finding,
        CapacityFinding::Conditional
    );
    assert_eq!(result.scenario.capacity_assumptions, vec![assumption]);
    assert_eq!(s, before);
    let mut invalid = scenario.clone();
    invalid
        .capacity_assumptions
        .push(invalid.capacity_assumptions[0].clone());
    assert_eq!(invalid.evaluate(&s), Err(Error::Invalid));
    invalid = scenario.clone();
    invalid.capacity_assumptions[0].evidence.version = Version(2);
    assert_eq!(invalid.evaluate(&s), Err(Error::Stale));
    invalid = scenario.clone();
    invalid.capacity_assumptions[0].amount.unit = "hours".into();
    assert_eq!(invalid.evaluate(&s), Err(Error::Invalid));
    invalid = scenario.clone();
    invalid.capacity_assumptions[0].explanation.clear();
    assert_eq!(invalid.evaluate(&s), Err(Error::Invalid));
    let mut unknown = s.clone();
    unknown.fresh = false;
    assert_eq!(
        scenario
            .evaluate(&unknown)
            .unwrap()
            .conditional_report
            .slices[0]
            .finding,
        CapacityFinding::Unknown
    );
    // Old serialized scenarios retain their original meaning.
    let mut legacy = serde_json::to_value(&scenario).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("capacity_assumptions");
    assert!(
        serde_json::from_value::<CapacityScenario>(legacy)
            .unwrap()
            .capacity_assumptions
            .is_empty()
    );
}
