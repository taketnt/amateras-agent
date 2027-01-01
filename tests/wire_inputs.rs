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

mod transport_status {
    use super::*;
    use amateras_agent::agent::{
        chat_completion_helpers::{
            is_sse_connection_error, stream_final_text, ORDERED_SSE_CONN_PHRASES,
        },
        error_classifier::FailoverReason,
        turn_api_error::ProviderFailure,
    };
    #[test]
    fn statusless_transport_errors() {
        for phrase in ORDERED_SSE_CONN_PHRASES {
            assert!(is_sse_connection_error(
                "APIError",
                None,
                &phrase.to_uppercase()
            ));
            assert!(!is_sse_connection_error("APIError", Some(401), phrase));
            assert!(!is_sse_connection_error("Other", None, phrase));
        }
        assert!(!is_sse_connection_error("APIError", None, "invalid field"));
    }
    fn reason(response: &Value, stream: bool) -> FailoverReason {
        ProviderFailure::from_response(response, &json!({"stream":stream}), &json!({}))
            .unwrap()
            .reason
    }
    #[test]
    fn pre_delivery_only() {
        let mut error =
            json!({"type":"APIError","error_message":"terminated","message":"terminated"});
        assert_eq!(reason(&error, true), FailoverReason::Timeout);
        assert_eq!(reason(&error, false), FailoverReason::Unknown);
        error["_partial_stream"] = true.into();
        assert_eq!(reason(&error, true), FailoverReason::Unknown);
    }
    #[test]
    fn http_verdict_wins() {
        let e = json!({"type":"APIError","error_message":"terminated","message":"terminated","status_code":429});
        assert_eq!(reason(&e, true), FailoverReason::RateLimit);
    }
    #[test]
    fn stream_text_excludes_reasoning() {
        let response = json!({"choices":[{"message":{"content":"answer","reasoning_content":"hidden"}}],"content":"other"});
        assert_eq!(stream_final_text(&response), "answer");
        assert_eq!(
            stream_final_text(
                &json!({"content":[{"text":"日"},{"thinking":"hidden"},{"text":"本"}]})
            ),
            "日本"
        );
        assert_eq!(
            stream_final_text(&json!({"choices":[{"message":{"tool_calls":[]}}]})),
            ""
        );
    }
    #[test]
    fn stream_text_preserves_empty_choice() {
        assert_eq!(
            stream_final_text(&json!({"choices":[{"message":{"content":""}}],"content":"stale"})),
            ""
        );
        assert_eq!(stream_final_text(&json!({"content":"visible"})), "visible");
    }
    #[test]
    fn event_marker() {
        let err = provider_stream_error_from_text(
            "event:  ERROR  \ndata: {\"message\":\"bad\"}\n\n",
            Some("error"),
        )
        .unwrap();
        assert_eq!(err.body["error"]["message"], "bad");
    }
}
mod scalar_checks {
    use super::*;
    use amateras_agent::{
        agent::chat_completion_helpers::{checks, normalized},
        gateway::run::{
            is_gateway_hidden_reasoning_incomplete_turn as hidden,
            should_clear_resume_pending_after_turn as clear,
        },
    };
    #[test]
    fn missing_answer_is_incomplete() {
        let mut row = json!({"partial":true,"error":"request remained incomplete after retries"});
        assert!(hidden(&row));
        row["final_response"] = json!("  ");
        assert!(hidden(&row));
        row["final_response"] = row["error"].clone();
        assert!(hidden(&row));
        row["final_response"] = json!("answer");
        assert!(!hidden(&row));
    }
    #[test]
    fn failures_keep_recovery() {
        for item in [
            json!({"failed":true}),
            json!({"interrupted":1}),
            json!({"partial":"yes"}),
            json!({"error":{"code":1}}),
            json!({"completed":false}),
        ] {
            assert!(!clear(&item));
        }
        assert!(clear(&json!({"completed":0,"error":""})));
    }
    #[test]
    fn bool_identity_and_null() {
        assert!(checks::Cfg(&json!({"enabled":false})).enabled_is_false());
        for x in [json!(0), json!("false"), Value::Null] {
            assert!(!checks::Cfg(&json!({"enabled":x})).enabled_is_false());
        }
        assert!(checks::Diag(&json!({})).first_chunk_at_is_null());
        assert!(!checks::Diag(&json!({"first_chunk_at":0})).first_chunk_at_is_null());
    }
    #[test]
    fn normalized_scalar_fallback() {
        assert_eq!(
            normalized::Cfg(&json!({"effort":"  HIGH "}))
                .effort_strip_lower()
                .as_deref(),
            Some("high")
        );
        assert_eq!(
            normalized::Cfg(&json!({"effort":false}))
                .effort_strip_lower()
                .as_deref(),
            Some("")
        );
        assert_eq!(
            normalized::Cfg(&json!({"effort":[1]})).effort_strip_lower(),
            None
        );
    }
    #[test]
    fn only_assistant_thinking_rows_drop() {
        let rows = [
            json!({"role":"user","content":"first"}),
            json!({"role":"assistant","content":"skip"}),
            json!({"role":"user","content":"second"}),
        ];
        let out = amateras_agent::agent::agent_runtime_helpers::drop_thinking_only_and_merge_users(
            &rows,
            None,
            |_| true,
            |_, _| {},
        );
        assert_eq!(out.len(), 1);
        assert!(out[0]["content"].as_str().unwrap().contains("second"));
    }
}

mod multipart_reply {
    use super::*;
    use amateras_agent::agent::{
        chat_completion_helpers::stream_final_text,
        reasoning_carriers::replay_message_parts,
        transports::{base::ProviderTransport, chat_completions::ChatCompletionsTransport},
        turn_response_check::{assistant_choice, TurnReply},
        turn_response_intake::normalize_model_response,
    };
    fn envelope(row: &Value) -> Value {
        json!({"choices":[{"message":row,"finish_reason":"stop"}]})
    }
    #[test]
    fn stored_and_replayed_lines_match() {
        let mut m = json!({"role":"assistant","content":["one",{"type":"reasoning","text":"why"},{"type":"text","text":"two"},{"type":"thinking","thinking":["w","hy"]},{"type":"text","text":null}]});
        let orig = m.clone();
        let (body, reason) = replay_message_parts(&mut m);
        assert_eq!(m, orig);
        assert_eq!(body, "one\ntwo");
        assert_eq!(reason, "why");
        assert_eq!(stream_final_text(&envelope(&m)), body);
        let n = normalize_model_response(m);
        assert_eq!(n["content"], body);
        assert_eq!(n["reasoning"], reason);
        assert_eq!(normalize_model_response(n.clone()), n);
    }
    #[test]
    fn transport_keeps_unsigned_thinking_separate() {
        let r=ChatCompletionsTransport.normalize_response(&envelope(&json!({"content":[{"type":"thinking","thinking":"work"},{"type":"text","text":"result"}]}))).unwrap();
        assert_eq!(r.content.as_deref(), Some("result"));
        assert_eq!(r.reasoning.as_deref(), Some("work"));
        assert!(!r.reasoning_promotion_veto);
    }
    #[test]
    fn signed_blocks_veto_plain_fallback() {
        for signed in [
            json!({"type":"redacted_thinking","data":"opaque"}),
            json!({"type":"thinking","signature":"opaque","thinking":"private"}),
        ] {
            let mut m = json!({"role":"assistant","content":[{"type":"thinking","text":"first"},signed,"result"]});
            assert_eq!(
                replay_message_parts(&mut m),
                ("result".into(), String::new())
            );
            let r = ChatCompletionsTransport
                .normalize_response(&envelope(&m))
                .unwrap();
            assert!(r.reasoning_promotion_veto);
            assert!(r.reasoning.is_none());
            assert_eq!(
                normalize_model_response(m)["reasoning_promotion_veto"],
                true
            );
        }
    }
    #[test]
    fn explicit_reasoning_wins_over_mirrored_blocks() {
        let m = json!({"role":"assistant","model_extra":{"reasoning_content":"original"},"content":[{"type":"reasoning","text":"copy"},"done"]});
        let r = ChatCompletionsTransport
            .normalize_response(&envelope(&m))
            .unwrap();
        assert_eq!(r.reasoning.as_deref(), Some("original"));
        assert_eq!(r.provider_data["reasoning_content"], "original");
        assert!(normalize_model_response(m)["reasoning"].is_null());
    }
    #[test]
    fn thought_marker_survives_replay() {
        let m = json!({"role":"assistant","model_extra":{"extra_content":{"google":{"thought":true,"thought_signature":"keep"}}},"reasoning":"prefix","content":["one","two"]});
        let r = ChatCompletionsTransport
            .normalize_response(&envelope(&m))
            .unwrap();
        assert!(r.content.is_none());
        assert_eq!(r.reasoning.as_deref(), Some("prefixone\ntwo"));
        assert!(r.reasoning_promotion_veto);
        assert_eq!(
            r.provider_data["extra_content"]["google"]["thought_signature"],
            "keep"
        );
        let n = normalize_model_response(m);
        assert!(n["content"].is_null());
        assert_eq!(normalize_model_response(n.clone()), n);
    }
    #[test]
    fn objects_are_not_replayed_as_json() {
        let mut m = json!({"content":{"text":"object","signature":"private"}});
        assert_eq!(replay_message_parts(&mut m), (String::new(), String::new()));
    }
    #[test]
    fn structured_refusal_supersedes_lists_and_nameless_calls() {
        let mut m = json!({"role":"assistant","content":[{"type":"thinking","text":"private"},"discard"],"model_extra":{"refusal":"declined"},"tool_calls":[{"function":{"arguments":"{}"}}]});
        let wire = envelope(&m);
        assert_eq!(replay_message_parts(&mut m), (String::new(), String::new()));
        assert_eq!(stream_final_text(&wire), "");
        let n = ChatCompletionsTransport.normalize_response(&wire).unwrap();
        assert_eq!(n.content.as_deref(), Some("declined"));
        assert_eq!(n.finish_reason, "content_filter");
        assert!(n.reasoning.is_none());
        assert_eq!(
            assistant_choice(wire.clone()).unwrap()["finish_reason"],
            "content_filter"
        );
        assert!(TurnReply::from_response(wire, &json!({}), &json!({})).is_err());
    }
    #[test]
    fn valid_call_or_prose_prevents_refusal_replacement() {
        for mut m in [
            json!({"content":"body","refusal":"ignore"}),
            json!({"content":["body"],"refusal":"ignore","tool_calls":[{"function":{"name":"report"}}]}),
        ] {
            assert_eq!(replay_message_parts(&mut m).0, "body");
            let n = ChatCompletionsTransport
                .normalize_response(&envelope(&m))
                .unwrap();
            assert_eq!(n.content.as_deref(), Some("body"));
            assert_eq!(n.finish_reason, "stop");
        }
    }
}

mod multipart_stream {
    use super::*;
    use amateras_agent::agent::chat_completion_helpers::{stream_final_text, ChatStream};
    fn stream(deltas: Vec<Value>) -> Value {
        let mut s = ChatStream::default();
        for d in deltas {
            s.feed(&json!({"choices":[{"delta":d}]}));
        }
        s.feed(&json!({"choices":[{"delta":{},"finish_reason":"stop"}]}));
        s.finish().unwrap()["choices"][0]["message"].clone()
    }
    #[test]
    fn hidden_types_never_render() {
        for kind in [
            "reasoning.text",
            " reasoning.summary ",
            "SUMMARY_TEXT",
            "Reasoning_summary",
            "thinking",
            "reasoning",
            "redacted_thinking",
        ] {
            let d = json!({"content":[{"type":kind,"text":"hidden"},{"text":"ok"}]});
            assert_eq!(stream_final_text(&d), "ok");
            assert_eq!(stream(vec![d])["content"], "ok");
        }
    }
    #[test]
    fn fragmented_thought_remains_hidden_after_finish() {
        let row = stream(vec![
            json!({"extra_content":{"thought":true},"content":"hidden"}),
            json!({"content":["a",{"text":"b"}]}),
        ]);
        assert_eq!(row["reasoning_content"], "hidden");
        assert_eq!(row["content"], "ab");
        assert_eq!(row["reasoning_promotion_veto"], true);
    }
    #[test]
    fn no_signature_downgrade() {
        let row = stream(vec![
            json!({"content":[{"type":"thinking","thinking":"secret","signature":"signed"}]}),
            json!({"content":"ok"}),
        ]);
        assert!(row["reasoning_content"].is_null());
        assert_eq!(row["content"], "ok");
        assert_eq!(row["reasoning_promotion_veto"], true);
    }
    #[test]
    fn thought_does_not_overwrite_explicit_reasoning() {
        let row = stream(vec![
            json!({"reasoning_content":"one","content":"two","provider_data":{"extra_content":{"google":{"thought":true}}}}),
        ]);
        assert_eq!(row["reasoning_content"], "onetwo");
        assert!(row["content"].is_null());
    }
    #[test]
    fn typed_reasoning_stream() {
        let row = stream(vec![
            json!({"content":[{"type":"thinking","thinking":["one","two"]},"visible"]}),
        ]);
        assert_eq!(row["reasoning_content"], "onetwo");
        assert_eq!(row["content"], "visible");
    }
    #[test]
    fn structured_thought_is_not_a_text_delta() {
        let d = json!({"content":{"type":"reasoning.text","text":"private"}});
        assert_eq!(stream_final_text(&d), "");
        assert_eq!(stream(vec![d, json!({"content":"ok"})])["content"], "ok");
    }
    #[test]
    fn missing_choice_text_does_not_resurrect_stale_body() {
        for m in [
            json!({"tool_calls":[]}),
            json!({"extra_content":{"google":{"thought":true}},"content":"hidden"}),
        ] {
            assert_eq!(
                stream_final_text(&json!({"choices":[{"message":m}],"content":"stale"})),
                ""
            );
        }
    }
}
