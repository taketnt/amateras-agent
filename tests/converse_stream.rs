use amateras_agent::agent::{
    bedrock_adapter::*,
    chat_completion_helpers::{interruptible_converse_stream, StreamEvent},
    interrupt_control::InterruptControl,
    transports::{base::ProviderTransport, bedrock::BedrockTransport},
};
use serde_json::{json, Value};
fn events() -> Vec<Value> {
    vec![
        json!({"messageStart":{"role":"assistant"}}),
        json!({"contentBlockDelta":{"contentBlockIndex":0,"delta":{"reasoningContent":{"text":"private"}}}}),
        json!({"contentBlockDelta":{"contentBlockIndex":0,"delta":{"reasoningContent":{"signature":"sig","redactedContent":[0,255]}}}}),
        json!({"contentBlockDelta":{"contentBlockIndex":1,"delta":{"text":"before"}}}),
        json!({"contentBlockStart":{"contentBlockIndex":2,"start":{"toolUse":{"name":"one","toolUseId":"a"}}}}),
        json!({"contentBlockDelta":{"contentBlockIndex":2,"delta":{"toolUse":{"input":"{\"a\":"}}}}),
        json!({"contentBlockStart":{"contentBlockIndex":3,"start":{"toolUse":{"name":"two","toolUseId":"b"}}}}),
        json!({"contentBlockDelta":{"contentBlockIndex":2,"delta":{"toolUse":{"input":"42}"}}}}),
        json!({"contentBlockStop":{"contentBlockIndex":3}}),
        json!({"contentBlockStop":{"contentBlockIndex":2}}),
        json!({"contentBlockDelta":{"contentBlockIndex":4,"delta":{"text":"after"}}}),
        json!({"messageStop":{"stopReason":"end_turn"}}),
        json!({"metadata":{"usage":{"inputTokens":7,"outputTokens":3,"cacheReadInputTokens":4,"cacheWriteInputTokens":2}}}),
    ]
}
#[test]
fn stream_interleaved() {
    let mut log = vec![];
    let result = interruptible_converse_stream(
        &InterruptControl::default(),
        (30., 60.),
        "model".into(),
        &mut |event| log.push(event),
        events().into_iter().map(Ok),
    )
    .unwrap();
    assert_eq!(
        log,
        vec![
            StreamEvent::Text("before".into()),
            StreamEvent::ToolStarted("one".into()),
            StreamEvent::ToolStarted("two".into())
        ]
    );
    assert_eq!(result.reasoning.as_deref(), Some("private"));
    assert_eq!(result.content.as_deref(), Some("before\nafter"));
    assert_eq!(result.finish_reason, "tool_calls");
    let calls = result.tool_calls.unwrap();
    assert_eq!(calls[0].arguments, r#"{"a":42}"#);
    assert_eq!(calls[1].arguments, "{}");
    let u = result.usage.unwrap();
    assert_eq!(
        (
            u.prompt_tokens,
            u.completion_tokens,
            u.total_tokens,
            u.cached_tokens
        ),
        (13, 3, 16, 4)
    );
    let d = &result.provider_data["reasoning_details"];
    assert_eq!(d[0]["signature"], "sig");
    assert_eq!(d[1]["data"], "AP8=");
    assert_eq!(d[2]["model"], "model");
}
#[test]
fn stream_missing_indices() {
    let input = json!({"stream":[{"contentBlockDelta":{"delta":{"text":"a"}}},{"contentBlockDelta":{"delta":{"text":"b"}}},{"contentBlockStop":{}},{"contentBlockDelta":{"delta":{"text":"c"}}},{"messageStop":{}}]});
    assert_eq!(
        BedrockTransport
            .normalize_response(&input)
            .unwrap()
            .content
            .unwrap(),
        "ab\nc"
    );
    assert!(BedrockTransport.validate_response(&input))
}
#[test]
fn stream_reject_incomplete() {
    for n in [0, 3, 6, 8, 11] {
        let mut input = events();
        input.truncate(n);
        assert!(normalize_converse_stream_events(&json!({"stream":input})).is_err());
    }
    let mut input = events();
    input.remove(7);
    assert!(normalize_converse_stream_events(&json!({"stream":input})).is_err());
    let mut s = ConverseStream::default();
    assert!(s
        .feed(&json!({"internalServerException":{"message":"private"}}))
        .is_err());
    assert!(s.feed(&json!({"messageStop":{}})).is_err());
    assert!(s.finish("m").is_err());
}
#[test]
fn stream_interrupt() {
    let control = InterruptControl::default();
    let mut displayed = vec![];
    let result = interruptible_converse_stream(
        &control,
        (30., 60.),
        "m".into(),
        &mut |event| {
            displayed.push(event);
            control.request(None, false, None, None);
        },
        events().into_iter().map(Ok),
    );
    assert!(result.is_err());
    assert_eq!(displayed.len(), 1);
}
fn row() -> Value {
    let raw = json!({"modelId":"amazon.nova","output":{"message":{"content":[{"reasoningContent":{"reasoningText":{"text":"detail","signature":"sig"},"redactedContent":[1,2]}},{"text":"answer"}]}}});
    let r = normalize_converse_response(&raw).unwrap();
    json!({"role":"assistant","content":r.content,"provider_data":r.provider_data})
}
#[test]
fn replay_issuer() {
    let messages = [json!({"role":"user","content":"hi"}), row()];
    let own = convert_for_model(&messages, Some("amazon.nova")).unwrap();
    let parts = &own["messages"][1]["content"];
    assert_eq!(
        parts[0]["reasoningContent"]["reasoningText"]["signature"],
        "sig"
    );
    assert_eq!(
        parts[1]["reasoningContent"]["redactedContent"],
        json!([1, 2])
    );
    let other = convert_for_model(&messages, Some("anthropic.claude")).unwrap();
    assert_eq!(other["messages"][1]["content"], json!([{"text":"answer"}]));
    let retry =
        recover_from_redacted_reasoning_rejection("ValidationException: encrypted data", &own)
            .unwrap();
    assert_eq!(retry["messages"][1]["content"].as_array().unwrap().len(), 2);
    assert!(recover_from_redacted_reasoning_rejection(
        "ValidationException: encrypted data",
        &retry
    )
    .is_none());
    assert!(recover_from_redacted_reasoning_rejection("other", &own).is_none());
}
#[test]
fn replay_edits_win() {
    let mut m = row();
    m["content"] = json!("edited");
    let data = convert_for_model(&[m], Some("amazon.nova")).unwrap();
    assert_eq!(data["messages"][0]["content"], json!([{"text":"edited"}]));
}
#[test]
fn replay_cache_and_reasoning() {
    let msgs = [
        json!({"role":"system","content":"s"}),
        json!({"role":"user","content":"u"}),
        json!({"role":"assistant","content":"a"}),
        json!({"role":"user","content":"b"}),
    ];
    let tools = [json!({"function":{"name":"foo"}})];
    let out=BedrockTransport.build_kwargs("us.amazon.nova-2-lite-v1",&msgs,Some(&tools),&json!({"temperature":0.5,"max_tokens":300,"top_p":0.5,"reasoning_config":{"effort":"high"}})).unwrap();
    assert!(out.get("inferenceConfig").is_none());
    assert_eq!(
        out["additionalModelRequestFields"]["reasoningConfig"]["maxReasoningEffort"],
        "high"
    );
    for path in ["/toolConfig/tools/1", "/messages/1/content/1", "/system/1"] {
        assert_eq!(out.pointer(path).unwrap()["cachePoint"]["type"], "default");
    }
    let plain = BedrockTransport
        .build_kwargs("cohere.embed", &msgs, Some(&tools), &json!({}))
        .unwrap();
    assert!(plain.get("toolConfig").is_none());
    assert!(!plain.to_string().contains("cachePoint"));
}
