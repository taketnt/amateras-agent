use amateras_agent::{
    agent::{
        bedrock_adapter,
        chat_completion_helpers::{provider_stream_decode_error, provider_stream_error_from_text},
    },
    gateway::platforms::{api_server, api_server_request_options::request_agent_overrides},
};
use serde_json::{json, Value};

#[test]
fn stream_inputs_distinguish_empty_and_invalid_data() {
    let empty = provider_stream_decode_error(" \n\t");
    assert_eq!(empty.body["error"]["code"], "provider_stream_empty_frame");
    let plain = provider_stream_decode_error(&"日".repeat(5000));
    assert_eq!(plain.body["error"]["code"], "provider_stream_non_json_data");
    assert_eq!(plain.raw_text.chars().count(), 4096);
    assert_eq!(plain.body["error"]["message"], plain.raw_text);
}

#[test]
fn stream_inputs_mask_before_returning_text() {
    let e = provider_stream_decode_error("Authorization: Bearer synthetic-example-0123456789");
    assert!(!e.raw_text.contains("synthetic-example"));
    assert!(!e.body.to_string().contains("synthetic-example"));
}

#[test]
fn stream_inputs_preserve_status() {
    let text = ": HTTP_STATUS/503\nevent: error\ndata: upstream unavailable\n\n";
    let err = provider_stream_error_from_text(text, Some("error_finish")).unwrap();
    assert_eq!(err.status_code, Some(503));
    assert_eq!(err.body["error"]["message"], "upstream unavailable");
    assert!(provider_stream_error_from_text(text, Some("stop")).is_none());
}

#[test]
fn stream_inputs_skip_empty_candidates() {
    let text = r#"{"message":false,"code":0,"error_code":"invalid","error_description":"details","param":""}"#;
    let e = provider_stream_error_from_text(text, Some("error")).unwrap();
    assert_eq!(
        e.body,
        json!({"error":{"message":"details","code":"invalid"}})
    );
}

#[test]
fn stream_inputs_bedrock_aliases() {
    use bedrock_adapter::wire_inputs::Response;
    assert_eq!(Response(&Value::Null).stop_reason(), "end_turn");
    let raw = json!({"modelId":"sample","stopReason":null});
    assert!(Response(&raw).stop_reason().is_null());
    assert_eq!(Response(&raw).model_id(), "sample");
}

#[test]
fn gateway_inputs_distinguish_defaults() {
    use api_server::wire_inputs::Body;
    let missing = json!({});
    assert_eq!(Body(&missing).deliver(), "local");
    for v in [
        Value::Null,
        json!(false),
        json!(0),
        json!(""),
        json!([]),
        json!({}),
    ] {
        let raw = json!({"deliver":v,"source":v});
        assert_eq!(Body(&raw).deliver(), &v);
        assert_eq!(Body(&raw).source(), "api_server");
    }
}

#[test]
fn gateway_inputs_borrow_requested_fields() {
    let raw = json!({"model":"override","provider":"local","model_options":{"reasoning":{"effort":"low"}}});
    assert!(std::ptr::eq(
        api_server::wire_inputs::Body(&raw).model_options(),
        &raw["model_options"]
    ));
    assert_eq!(
        request_agent_overrides(&raw, None, false),
        json!({"requested_model":"override","requested_provider":"local","model_options":raw["model_options"]})
    );
}
#[test]
fn gateway_inputs_never_copy_unknown_fields() {
    assert_eq!(
        request_agent_overrides(
            &json!({"model":"virtual","extra":true,"model_options":false}),
            Some("virtual"),
            true
        ),
        json!({})
    );
}

#[test]
fn stream_inputs_nullable_identifiers() {
    use amateras_agent::gateway::session_readiness::wire_inputs::Params;
    for empty in [json!(""), json!(false), json!([]), json!(0)] {
        assert!(Params(&json!({"provider":empty})).provider().is_null());
    }
    assert_eq!(Params(&json!({"provider":"local"})).provider(), "local");
}
