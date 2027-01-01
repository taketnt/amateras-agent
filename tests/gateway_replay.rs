use amateras_agent::gateway::{
    message_timestamps::{render_user_content_with_timestamp, FixedZone},
    run::{message_timestamps_enabled, prepare_gateway_replay, strip_auto_continue_noise},
};
use serde_json::{json, Value};
fn replay(rows: &[Value], enabled: bool) -> (Vec<Value>, Option<String>) {
    prepare_gateway_replay(
        rows,
        Some("observed Telegram group context"),
        &json!({"gateway":{"message_timestamps":enabled}}),
        Some(&FixedZone {
            offset_seconds: 0,
            name: "UTC",
        }),
        |_| false,
    )
}

#[test]
fn replay_filters_logs_and_separates_observed_context() {
    let rows = json!([{"role":"session_meta","content":"internal"},{"role":"system","content":"system seed"},
        {"role":"user","observed":true,"content":" context 1 "},{"role":"user","observed":true,"content":" context 2 "},
        {"role":"user","content":"real question","private":"do not copy"}]);
    let (msgs, context) = replay(rows.as_array().unwrap(), false);
    assert_eq!(context.as_deref(), Some("context 1\ncontext 2"));
    assert_eq!(msgs, [json!({"role":"user","content":"real question"})]);
    let (all, ctx) =
        prepare_gateway_replay(rows.as_array().unwrap(), None, &Value::Null, None, |_| {
            false
        });
    assert_eq!(all.len(), 3);
    assert!(ctx.is_none());
}

#[test]
fn replay_retains_only_valid_assistant_sidecars() {
    let answer = json!({"role":"assistant","content":"","api_content":"reply","reasoning_content":"","reasoning":"","reasoning_details":[],"codex_message_items":[{"phase":"final_answer"}],"finish_reason":"stop","timestamp":123,"private":false});
    let (msgs, _) = replay(
        &[
            answer,
            json!({"role":"assistant","content":"","api_content":""}),
        ],
        false,
    );
    assert_eq!(
        msgs,
        [
            json!({"role":"assistant","content":"","api_content":"reply","reasoning_content":"","codex_message_items":[{"phase":"final_answer"}],"finish_reason":"stop"})
        ]
    );
}

#[test]
fn replay_clean_resume_and_mirrored_text() {
    let prefix = "[System note: A new message arrived] [System note: Your previous turn stopped]";
    assert_eq!(strip_auto_continue_noise("[System note: A new message"), "");
    assert_eq!(
        strip_auto_continue_noise("question [System note: A new message]"),
        "question [System note: A new message]"
    );
    let (msgs, _) = replay(
        &[
            json!({"role":"user","content":prefix}),
            json!({"role":"user","content":format!("{prefix}  続き"),"api_content":"old"}),
            json!({"role":"assistant","content":"ok","mirror":true,"mirror_source":"other","api_content":"old"}),
        ],
        false,
    );
    assert_eq!(
        msgs,
        [
            json!({"role":"user","content":"続き"}),
            json!({"role":"assistant","content":"[Delivered from other] ok"})
        ]
    );
}

#[test]
fn replay_keeps_tool_rows_and_aligns_results() {
    let calls = json!({"role":"assistant","tool_calls":[{"id":"one"},{"id":"two"}],"content":null});
    let (msgs, _) = replay(
        &[
            calls.clone(),
            json!({"role":"tool","tool_call_id":"two","content":"B","timestamp":3,"observed":true}),
            json!({"role":"tool","tool_call_id":"one","content":"A"}),
        ],
        false,
    );
    assert_eq!(msgs[0], calls);
    assert_eq!(msgs[1]["content"], "A");
    assert_eq!(
        msgs[2],
        json!({"role":"tool","tool_call_id":"two","content":"B"})
    );
}

#[test]
fn stamp_configuration() {
    for cfg in [
        json!({}),
        json!({"gateway":{"message_timestamps":{}}}),
        json!({"gateway":false}),
    ] {
        assert!(!message_timestamps_enabled(&cfg));
    }
    for v in [json!(true), json!({"enabled":true})] {
        assert!(message_timestamps_enabled(
            &json!({"gateway":{"message_timestamps":v}})
        ));
    }
}

#[test]
fn stamp_rebuilds_vision_and_drops_stale_text() {
    let epoch = json!(1700000000);
    let zone = FixedZone {
        offset_seconds: 0,
        name: "UTC",
    };
    let expected = render_user_content_with_timestamp("user", &epoch, Some(&zone));
    let rows = ["old", "[The user sent an image: details]", &expected]
        .map(|s| json!({"role":"user","content":"user","timestamp":epoch,"api_content":s}));
    let (msgs, _) = replay(&rows, true);
    assert_ne!(expected, "user");
    assert_eq!(msgs[0]["content"], expected);
    assert!(msgs[0].get("api_content").is_none());
    assert_eq!(
        msgs[1]["api_content"],
        render_user_content_with_timestamp(
            "[The user sent an image: details]",
            &epoch,
            Some(&zone)
        )
    );
    assert_eq!(msgs[2]["api_content"], expected);
}

#[test]
fn stamp_preserves_identity_and_summary() {
    let row = json!({"role":"user","content":"summary","timestamp":1700000000,"_compressed_summary":true,
        "message_uid":"abc","_absorbed_message_uids":["other"],"_db_persisted":true,"_db_row_snapshot":"snapshot",
        "display_metadata":{"typed_ask":"ask"},"_merged_durable_rows":[1]});
    let (msgs, _) = replay(std::slice::from_ref(&row), true);
    assert_eq!(msgs, [row]);
}

#[test]
fn replay_inline_stamp_survives_cleanup() {
    let zone = FixedZone {
        offset_seconds: 0,
        name: "UTC",
    };
    let raw = render_user_content_with_timestamp(
        "[System note: Your previous turn stopped] ask",
        &json!(1700000000),
        Some(&zone),
    );
    let (msgs, _) = replay(
        &[json!({"role":"user","content":raw,"timestamp":1700004000})],
        true,
    );
    assert_eq!(
        msgs[0]["content"],
        render_user_content_with_timestamp("ask", &json!(1700000000), Some(&zone))
    );
}
#[test]
fn replay_only_tool_keys_bypass_plain_filter() {
    let row =
        json!({"role":"assistant","content":"","tool_calls":[],"provider_state":5,"observed":true});
    let (msgs, _) = replay(&[row], false);
    assert_eq!(
        msgs,
        [json!({"role":"assistant","content":"","tool_calls":[],"provider_state":5})]
    );
}
#[test]
fn replay_removed_notes_and_restated_tasks() {
    let row = json!({"role":"user","content":"task","timestamp":1700000000,"display_metadata":{"compaction_inflight_task_restatement":true,"extra":"drop"}});
    let (msgs, _) = replay(&[row], true);
    assert_eq!(msgs[0]["content"], "task");
    assert_eq!(
        msgs[0]["display_metadata"],
        json!({"compaction_inflight_task_restatement":true})
    );
}
#[test]
fn option_progress_flags() {
    use amateras_agent::gateway::run::compression_progress_notices_enabled as enabled;
    for yes in [json!(" Yes "), json!(true), json!("on"), json!(1)] {
        assert!(enabled(&json!({"compression":{"progress_notices":yes}})));
    }
    for cfg in [
        json!({}),
        json!({"compression":true}),
        json!({"compression":{"progress_notices":"off"}}),
    ] {
        assert!(!enabled(&cfg))
    }
}
#[test]
fn option_insert_preserves_null_and_false() {
    use amateras_agent::agent::agent_runtime_helpers::object_edits::ClientKwargs;
    let mut opts = json!({});
    assert_eq!(
        *ClientKwargs(&mut opts).setdefault_max_retries().unwrap(),
        0
    );
    for val in [Value::Null, json!(false), json!(8)] {
        opts["max_retries"] = val.clone();
        assert_eq!(
            *ClientKwargs(&mut opts).setdefault_max_retries().unwrap(),
            val
        );
    }
}
#[test]
fn option_take_distinguishes_missing_from_null() {
    use amateras_agent::agent::moonshot_schema::object_edits::Repaired;
    use amateras_agent::native::inputs::FieldError;
    let mut obj = json!({"enum":null,"type":"number"});
    assert_eq!(Repaired(&mut obj).pop_enum_field(), Ok(Value::Null));
    assert_eq!(
        Repaired(&mut obj).pop_enum_field(),
        Err(FieldError::Missing("enum"))
    );
    assert_eq!(Repaired(&mut obj).pop_nullable(), Ok(Value::Null));
    assert_eq!(obj, json!({"type":"number"}));
}
#[test]
fn option_schema_defaults_do_not_alias() {
    use amateras_agent::agent::moonshot_schema::sanitize_moonshot_tool_parameters as clean;
    let mut first = clean(&json!({}));
    first["properties"]["n"] = json!({"type":"number"});
    assert_eq!(clean(&json!({}))["properties"], json!({}));
    assert_eq!(
        clean(&json!({"properties":null}))["properties"],
        Value::Null
    );
}
