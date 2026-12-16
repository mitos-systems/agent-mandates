use agent_mandates::{typed::*, *};
use serde_json::{Value, json};

#[test]
fn schema_and_rust_share_wire_vectors() {
    let examples: Vec<Value> = serde_json::from_str(include_str!("fixtures/wire.json")).unwrap();
    for case in examples {
        let kind = RequestKind::ALL
            .iter()
            .find(|k| format!("{k:?}") == case["kind"])
            .unwrap();
        let input = serde_json::to_vec(&case["input"]).unwrap();
        assert_eq!(
            kind.validate(&input, input.len()).is_ok(),
            case["valid"],
            "{case}"
        );
        assert_eq!(kind.validate(&input, input.len() - 1), Err(Error::Limit));
    }
}

#[test]
fn strict_json_detects_duplicate_keys_even_in_nested_maps() {
    let input = br#"{"operation":"read","resources":["x"],"recipients":[],"purpose":"p","amounts":{"x":1,"\u0078":2}}"#;
    assert_eq!(
        decode::<AccessRequest>(input, input.len()),
        Err(Error::Invalid)
    );
    let input = br#"{"Join":{"expected":1,"expected":1}}"#;
    assert_eq!(
        decode::<ExchangeCommand>(input, input.len()),
        Err(Error::Invalid)
    );
}

#[test]
fn typed_arguments_retain_the_legacy_wire_format() {
    assert!(ConversationId::try_from("").is_err());
    assert!(decode::<EffectId>(br#""""#, 100).is_err());
    assert!(ProposalRevision::try_from(0).is_err());
    let request = ExchangeRequest::accept(
        ConversationId::try_from("s").unwrap(),
        2.try_into().unwrap(),
        "r".into(),
        "m".into(),
        1.try_into().unwrap(),
        ProposalId::try_from("p").unwrap(),
        1.try_into().unwrap(),
    );
    let encoded = serde_json::to_value(request).unwrap();
    assert_eq!(
        encoded,
        json!({"session":"s","representative":"r","mandate":{"id":"m","version":1},
        "command":{"Accept":{"expected":2,"proposal":{"id":"p","version":1}}}})
    );
    let spend = Command::spend("r".into(), 3.try_into().unwrap(), ExecutionBudget(u64::MAX));
    let bytes = serde_json::to_vec(&spend).unwrap();
    assert_eq!(decode::<Command>(&bytes, bytes.len()), Ok(spend));
    assert_eq!(Version(u64::MAX).next(), Err(Error::Limit));
}

#[test]
fn terminal_states_are_absorbing_and_unknown_delivery_only_reconciles() {
    use ActionEvent::*;
    for state in [
        ActionState::Succeeded,
        ActionState::Failed,
        ActionState::Cancelled,
    ] {
        for event in [Commit, Dispatch, Cancel, Success, Failure, Uncertain] {
            assert_eq!(state.step(event), Err(Error::Invalid));
        }
    }
    for event in [Commit, Dispatch, Cancel] {
        assert_eq!(
            ActionState::UnknownDelivery.step(event),
            Err(Error::Invalid)
        );
    }
    for state in [
        SessionState::Agreed,
        SessionState::Closed,
        SessionState::Expired,
    ] {
        for event in [
            SessionEvent::Join,
            SessionEvent::Agree,
            SessionEvent::Close,
            SessionEvent::Expire,
        ] {
            assert_eq!(state.step(event), Err(Error::Invalid));
        }
    }
}

#[test]
fn detailed_decode_reports_paths_and_preserves_strict_rejections() {
    for (input, path, reason) in [
        (
            r#"{"Spend":{"id":"a","expected":1,"amount":"no"}}"#,
            "$.Spend.amount",
            "invalid type",
        ),
        (
            r#"{"Spend":{"id":"a","expected":1}}"#,
            "$.Spend",
            "missing field",
        ),
        (
            r#"{"Spend":{"id":"a","expected":1,"amount":1,"amount":2}}"#,
            "$.Spend",
            "duplicate member",
        ),
        (r#"{"Spend":["a",1,2]}"#, "$.Spend", "invalid type"),
        (
            r#"{"Spend":{"id":"a","expected":1,"amount":2}} {}"#,
            "$",
            "trailing",
        ),
    ] {
        let err = decode_detailed::<Command>(input.as_bytes(), 1024).unwrap_err();
        assert_eq!(err.path, path, "{err}");
        assert!(err.reason.contains(reason), "{err}");
        assert_eq!(err.error, Error::Invalid);
        assert_eq!(decode::<Command>(input.as_bytes(), 1024), Err(err.error));
    }
    let err = decode_detailed::<Command>(b"{}", 1).unwrap_err();
    assert_eq!(err.error, Error::Limit);
    assert_eq!(err.path, "$");
}
