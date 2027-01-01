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

#[test]
fn direct_agent_fields_borrow_original_keys() {
    use amateras_agent::native::inputs::FieldError;
    use bedrock_adapter::required_inputs::Block;
    let body = json!({"reasoningContent":false,"toolUse":null,"reasoning_content":"other"});
    let block = Block(&body);
    assert_eq!(block.text(), Err(FieldError::Missing("text")));
    assert_eq!(block.tool_use(), Ok(&Value::Null));
    assert!(std::ptr::eq(
        block.reasoning_content().unwrap(),
        &body["reasoningContent"]
    ));
}
#[test]
fn direct_agent_fields_are_branch_local() {
    use amateras_agent::agent::chat_completion_helpers::required_inputs::Tc;
    for input in [json!([]), json!("private"), json!(0), json!(null)] {
        assert_eq!(
            Tc(&input).function().unwrap_err().to_string(),
            "expected a JSON object"
        );
    }
    let body = json!({"type":"function","function":{}});
    assert_eq!(Tc(&body).type_field().unwrap(), "function");
    assert_eq!(Tc(&body).id().unwrap_err().to_string(), "missing field: id");
}
#[test]
fn direct_gateway_admission_rejects_incomplete_rows() {
    use amateras_agent::gateway::platforms::api_server_response_admissions::admitted_context;
    let mut row = json!({"principal_id":"api","payload":{"api_turn_v1":{},"text":"hello"}});
    assert_eq!(
        admitted_context(&row, false).unwrap()["user_message"],
        "hello"
    );
    row.as_object_mut().unwrap().remove("principal_id");
    assert_eq!(admitted_context(&row, false), Err("permission_denied"));
    assert_eq!(
        admitted_context(&json!({"principal_id":"api"}), true),
        Err("permission_denied")
    );
}
#[test]
fn direct_gateway_fields_keep_empty_values() {
    use amateras_agent::gateway::platforms::api_server_runs::required_inputs::Record;
    for value in [
        json!(""),
        json!(0),
        json!([]),
        json!({}),
        json!(false),
        json!(null),
    ] {
        let data = json!({"status":value});
        assert_eq!(Record(&data).status(), Ok(&value));
        assert!(Record(&data).run_id().is_err());
    }
}

#[test]
fn aliases_preserve_final_false_and_original_keys() {
    use amateras_agent::agent::chat_completion_helpers::alternatives::Payload;
    let p =
        json!({"code":0,"error_code":"","type":false,"error_description":"next","error":"last"});
    assert_eq!(Payload(&p).code_or_error_code_or_type(), false);
    assert!(std::ptr::eq(
        Payload(&p).message_or_error_description_or_error(),
        &p["error_description"]
    ));
    assert_eq!(Payload(&p).code_or_error_code(), "");
}
#[test]
fn aliases_gateway_recovery() {
    use amateras_agent::gateway::run::should_clear_resume_pending_after_turn as clear;
    assert!(clear(
        &json!({"completed":true,"failed":false,"partial":null,"error":""})
    ));
    for field in ["interrupted", "failed", "partial", "error"] {
        assert!(!clear(&json!({(field):"stop"})));
    }
}
#[test]
fn aliases_model_default() {
    use amateras_agent::hermes_cli::config::split_model_config_default as split;
    for (input, m, p) in [
        (json!(" demo "), "demo", ""),
        (
            json!({"model":"","default":"other","provider":" p "}),
            "other",
            "p",
        ),
        (json!({"model":"m","default":"alt"}), "m", ""),
        (Value::Null, "", ""),
    ] {
        assert_eq!(split(&input), (String::from(m), String::from(p)));
    }
}
#[test]
fn membership_presence_is_independent_of_value() {
    use amateras_agent::hermes_cli::config::{membership::Config, normalize_max_turns_config};
    let body = json!({"agent":{"max_turns":null},"max_turns":9,"fallback_model":false});
    assert_eq!(Config(&body).fallback_model(), Some(true));
    assert_eq!(Config(&json!({})).max_turns(), Some(false));
    assert_eq!(
        normalize_max_turns_config(body)["agent"]["max_turns"],
        Value::Null
    );
}
#[test]
fn membership_container_types() {
    use amateras_agent::gateway::run::membership::Msg;
    for (obj, found) in [
        (json!({"tool_calls":null}), Some(true)),
        (json!(["tool_calls"]), Some(true)),
        (json!(["tool_calls_and_more"]), Some(false)),
        (json!("tool_calls_and_more"), Some(true)),
        (Value::Null, None),
    ] {
        assert_eq!(Msg(&obj).tool_calls(), found);
    }
}
