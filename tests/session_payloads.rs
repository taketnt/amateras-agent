use amateras_agent::session_rules::{
    api_payloads::*, prompt_commands::*, replay_blocks::*, results::*, route_entries::*,
};
use serde_json::{json, Value};

#[test]
fn replay_preserves_rich_content_and_thinking() {
    let signed = json!({"type":"thinking","signature":"opaque"});
    let rich = json!({"type":"text","text":"a","citations":[1]});
    let tool = json!({"type":"tool_use"});
    let rows = vec![
        signed.clone(),
        rich.clone(),
        tool.clone(),
        json!({"type":"text","text":"b"}),
    ];
    assert_eq!(
        resync_ordered_sidecar(&rows, "x", Sidecar::Anthropic),
        vec![
            signed.clone(),
            json!({"type":"text","text":"x"}),
            tool.clone()
        ]
    );
    let v = carry_into_ordered_sidecar(&rows, "[", "]", Sidecar::Anthropic);
    assert_eq!(
        v,
        vec![
            signed,
            json!({"type":"text","text":"["}),
            rich,
            tool,
            json!({"type":"text","text":"b]"})
        ]
    );
    let t = json!({"toolUse":{}});
    assert_eq!(
        carry_into_ordered_sidecar(std::slice::from_ref(&t), "a", "b", Sidecar::Bedrock),
        vec![json!({"text":"ab"}), t]
    );
}
#[test]
fn codex_invalidates_only_changed_ids() {
    let a = json!({"id":"a","type":"message","role":"assistant","content":[{"type":"output_text","text":"X"}]});
    let b = json!({"id":"b","type":"reasoning"});
    let result = carry_into_codex_items(&[a.clone(), b.clone()], "a", "b").unwrap();
    assert_eq!(result[0]["content"][0]["text"], "aXb");
    assert!(result[0].get("id").is_none());
    assert_eq!(result[1], b);
    assert_eq!(a["id"], "a");
    assert_eq!(carry_into_codex_items(&[b], "x", ""), None);
}
#[test]
fn exact_identity_precedes_stale_position() {
    let r = json!({"result":{"tools":[1],"current_turn_user_idx":0,"current_turn_message_uid":"live","messages":[{"role":"user","content":"repeat"},{"role":"assistant"},{"role":"user","_absorbed_message_uids":["live"],"api_content":[1],"content":"repeat"},{"role":"assistant","content":"yes","_turn_token":"ephemeral","_merged_turn_spans":[]}] }});
    let out = compact_result(&r, &json!("repeat"));
    let v = &out["result"];
    assert_eq!(v["messages"], json!([{"role":"assistant","content":"yes"}]));
    assert!(v.get("tools").is_none());
    assert_eq!(v["_turn_user_row"]["api_content"], json!([1]));
    assert_eq!(compact_result(&out, &Value::Null), out);
    assert_eq!(r["result"]["messages"].as_array().unwrap().len(), 4);
}
#[test]
fn missing_uid_never_matches_by_text() {
    let mut v = json!({"current_turn_message_uid":"dropped","messages":[{"role":"user","content":"x"},{"role":"tool","message_uid":"t"},{"role":"assistant"}]});
    assert_eq!(result_turn_start(&v, &json!("x")), (2, None));
    v["current_turn_message_uids"] = json!(["t"]);
    assert_eq!(result_turn_start(&v, &Value::Null), (1, None));
    v["failure_reason"] = "content_policy_blocked".into();
    assert_eq!(result_turn_start(&v, &Value::Null), (3, None));
    let rows = vec![
        json!({"role":"user","content":"live"}),
        json!({"role":"user","display_kind":"steer","content":"m"}),
        json!({"role":"user","_compressed_summary":true,"content":"summary"}),
    ];
    assert_eq!(reanchor_current_turn_user_idx(&rows, &json!("m")), Some(0));
}
#[test]
fn images_require_a_matching_committed_digest() {
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let img = json!({"type":"image_url","image_url":{"url":"data:image/png;base64,YWJj","detail":"high"}});
    let p =
        json!({"text":[img,img],"api_turn_v1":{"media":[{"sha256":"unknown"},{"sha256":digest}]}});
    let out = compacted_api_payload(&p, "other").unwrap();
    assert_eq!(out["text"][0], img);
    assert_eq!(
        out["text"][1]["image_url"]["url"],
        format!("{RETAINED}{digest}")
    );
    assert_eq!(out["text"][1]["image_url"]["detail"], "high");
    for s in [
        "data:image/png;base64,SQ!=",
        "data:image/png;base64,QQ",
        "data:text/html;base64,YQ==",
    ] {
        assert!(data_url_bytes(s).is_none());
    }
    assert_eq!(
        data_url_bytes("data:image/jpeg;base64,YQ==").unwrap().1,
        b"a"
    );
}
#[test]
fn responses_retain_scrubbed_history() {
    assert!(
        compacted_api_payload(&json!({"api_turn_v1":{"history":[]}}), "responses:empty").is_none()
    );
    let a = json!({"type":"input_audio","data":"secret"});
    let p = json!({"text":[a],"api_turn_v1":{"history":[{"content":[a],"api_content":[a]}]}});
    let out = compacted_api_payload(&p, "responses:1").unwrap();
    assert!(carries_audio(&p));
    assert!(!carries_audio(&out));
    assert!(!out.to_string().contains("secret"));
    assert!(out["api_turn_v1"]["history"].is_array());
    assert_eq!(compacted_api_payload(&out, "responses:1"), None);
    assert!(compacted_api_payload(&p, "chat").unwrap()["api_turn_v1"]["history"].is_null());
}
#[test]
fn scoped_session_keys_and_privacy_filters() {
    let mut s = json!({"platform":"slack","scope_id":"T","chat_type":"group","chat_id":"C","thread_id":"1","user_id":"U"});
    assert_eq!(
        build_session_key(&s, true, false, None).unwrap(),
        "agent:main:slack:group:T:C:1"
    );
    assert_eq!(
        build_session_key(&s, true, true, Some("main")).unwrap(),
        "agent:main~:slack:group:T:C:1:U"
    );
    s["chat_type"] = "dm".into();
    s["chat_id"] = Value::Null;
    assert_eq!(
        build_session_key(&s, true, true, None).unwrap(),
        "agent:main:slack:dm:T:U:1"
    );
    assert!(!is_path_unsafe("spaces/A/threads/B", false));
    assert!(is_path_unsafe("../x", false));
    assert!(is_path_unsafe("C:x", true));
    assert_eq!(
        sanitize_model_override(&json!({"api_key":"secret","model":"m","api_mode":"v"})),
        Some(json!({"model":"m"}))
    );
    let mut pin = json!({"version":1,"context_key":"k","context_prompt":"p","other":"ignore"});
    assert!(sanitize_prompt_pin(&pin).is_none());
    pin["redact_pii"] = false.into();
    assert!(sanitize_prompt_pin(&pin).unwrap().get("other").is_none());
}
#[test]
fn command_reconstruction_respects_attachment_boundaries() {
    for (s,expected) in [
 ("@File:a\n\n[/plan — plan mode] For this turn, you are in PLAN MODE\nTask to plan:\nwrite\n\nWrite the plan for an implementer with zero context\n@file:z","@File:a\n\n/plan write\n@file:z"),
 ("[/learn] The user wants you to learn a reusable skill from","/learn"),
 ("[/init] The user wants you to UPDATE the existing AGENTS.md","/init"),
 ("Set up the 'foo' automation for me (automation blueprint 'abc'). Questions:\nAsk me for each of these, one at a time, offering the default in brackets","/blueprint abc")
 ]{assert_eq!(typed_prompt_command(s).as_deref(),Some(expected))}
    assert!(typed_prompt_command("plain").is_none());
}
