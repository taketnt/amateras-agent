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

mod live {
    use super::*;
    use amateras_agent::gateway::run::*;
    #[test]
    fn longer_only_when_unpersisted() {
        let stored = [json!({"role":"user","content":"a","_db_persisted":true})];
        let mut cache = vec![
            stored[0].clone(),
            json!({"role":"assistant","content":"b","_db_persisted":true}),
        ];
        assert_eq!(select_cached_agent_history(&stored, None), stored);
        assert_eq!(select_cached_agent_history(&stored, Some(&cache)), stored);
        cache[1]["_db_persisted"] = false.into();
        assert_eq!(select_cached_agent_history(&stored, Some(&cache)), cache);
        assert_eq!(
            select_cached_agent_history(&stored, Some(&cache[1..])),
            stored
        );
    }
    #[test]
    fn warnings_and_scaffolding_are_not_evidence() {
        use amateras_agent::session_rules::turns::ORDERED_EPHEMERAL_SCAFFOLDING_FLAGS;
        let stored = [json!({"_db_persisted":true})];
        for flag in ORDERED_EPHEMERAL_SCAFFOLDING_FLAGS
            .iter()
            .copied()
            .chain(["_projected_orphan"])
        {
            let live = [stored[0].clone(), json!({(flag):true})];
            assert_eq!(select_cached_agent_history(&stored, Some(&live)), stored);
        }
    }
    #[test]
    fn newest_legacy_row_has_no_timestamp() {
        let mut rows = vec![
            json!({"role":"assistant","timestamp":7}),
            json!({"role":"system","timestamp":9}),
            json!({"role":"session_meta"}),
            Value::Null,
        ];
        assert_eq!(last_transcript_timestamp(&rows), Some(&json!(7)));
        rows.push(json!({"role":"user","content":"legacy"}));
        assert_eq!(last_transcript_timestamp(&rows), None);
    }
    #[test]
    fn separate_context_and_persisted_text() {
        let current = json!("answer this");
        let cache = [
            json!({"role":"user","observed":true,"content":"chatter"}),
            json!({"role":"assistant","content":"prior"}),
        ];
        let (history, body) = build_gateway_agent_input(
            &[],
            Some(&cache),
            &current,
            Some("observed Telegram group context"),
            &Value::Null,
            None,
            |_| false,
        );
        assert_eq!(history, [cache[1].clone()]);
        assert_eq!(current, "answer this");
        let text = body.as_str().unwrap();
        assert!(text.contains("context only, not requests]\nchatter\n\n"));
        assert!(text.ends_with("\nanswer this"));
        assert_eq!(cache[0]["content"], "chatter");
    }
    #[test]
    fn ordinary_context_unchanged() {
        let rows = [json!({"role":"user","observed":true,"content":"history"})];
        let (history, body) =
            build_gateway_agent_input(&rows, None, &json!("ask"), None, &Value::Null, None, |_| {
                false
            });
        assert_eq!(history, [json!({"role":"user","content":"history"})]);
        assert_eq!(body, "ask");
    }
}

mod delivery {
    use super::*;
    use amateras_agent::gateway::run::*;
    #[test]
    fn first_text_only() {
        let body = json!([{"type":"image_url","image_url":{"url":"local"}},{"type":"text","text":"ask"},{"type":"text","text":"later"}]);
        let out = wrap_current_message_with_observed_context(&body, Some("observed"));
        assert_eq!(out[0], body[0]);
        assert!(out[1]["text"].as_str().unwrap().ends_with("\nask"));
        assert_eq!(out[2], body[2]);
        assert_eq!(body[1]["text"], "ask");
    }
    #[test]
    fn media_only_gains_one_text_part() {
        let body = json!([{"type":"image"}]);
        let out = wrap_current_message_with_observed_context(&body, Some("observed"));
        assert_eq!(out[0]["type"], "text");
        assert_eq!(out[1], body[0]);
        assert_eq!(
            wrap_current_message_with_observed_context(&body, Some("")),
            body
        );
        assert_eq!(
            wrap_current_message_with_observed_context(&Value::Null, Some("a")),
            Value::Null
        );
    }
    #[test]
    fn interim_keeps_route() {
        let info = json!({"thread":"a","_interim_send":false});
        assert_eq!(
            interim_metadata(&info),
            json!({"thread":"a","_interim_send":true})
        );
        assert_eq!(info["_interim_send"], false);
        assert_eq!(
            interim_metadata(&Value::Null),
            json!({"_interim_send":true})
        );
    }
    #[test]
    fn discord_lifecycle_only() {
        let info = json!({"thread":"a"});
        assert_eq!(
            non_conversational_metadata(" Discord ", &info),
            json!({"thread":"a","non_conversational":true})
        );
        assert_eq!(non_conversational_metadata("other", &info), info);
        assert_eq!(
            non_conversational_metadata("other", &Value::Null),
            Value::Null
        );
    }
}

mod stream_boundaries {
    use amateras_agent::gateway::stream_consumer_redact::{
        redact_settled, redact_to_fixpoint, settled_end,
    };
    use std::cell::Cell;
    #[test]
    fn partial_phone_groups() {
        for tail in ["+81 ", "+81 (3) 1234 ", "+81-3-1234-5"] {
            let text = format!("先頭\nnumber {tail}");
            assert_eq!(&text[..settled_end(&text)], "先頭\n");
        }
    }
    #[test]
    fn open_quoted_flag_across_lines() {
        for flag in ["--api-key=", "-p ", "--access-token ", "--password="] {
            let text = format!("intro\nrun {flag}\"value\\\"\nmore words ");
            assert_eq!(&text[..settled_end(&text)], "intro\nrun");
            let closed = format!("{text}\"\nready ");
            assert_eq!(settled_end(&closed), closed.len());
        }
    }
    #[test]
    fn unfinished_footer_cannot_release_key() {
        let start = "before\n-----BEGIN PRIVATE KEY-----\nabc def\n";
        for tail in ["", "-----END ", "-----END PRIVATE KEY-----"] {
            let text = format!("{start}{tail}");
            assert_eq!(&text[..settled_end(&text)], "before\n");
        }
        let text = format!("{start}-----END PRIVATE KEY-----\nnext ");
        assert_eq!(settled_end(&text), text.len());
    }
    #[test]
    fn private_lines_require_a_complete_marker() {
        let text = "safe\nPrivate-Lines: 2\nabcd efgh\nPrivate-MA";
        assert_eq!(&text[..settled_end(text)], "safe\n");
        let closed = format!("{text}C: abc\n");
        assert_eq!(settled_end(&closed), closed.len());
    }
    #[test]
    fn control_split_header() {
        let text = "ok\nAuthori\u{200b}zation: Basic abc ";
        assert_eq!(&text[..settled_end(text)], "ok\n");
    }
    #[test]
    fn prefix_rewrite_holds_new_text_without_dropping_it() {
        let text = "alpha beta rest";
        let mask = |s: &str| s.replace("alpha beta", "***");
        let (held, n) = redact_settled(text, "alpha ", false, &mask);
        assert_eq!(held, text);
        assert_eq!(&held[..n], "alpha ");
        assert_eq!(
            redact_settled(&held, &held[..n], true, &mask),
            ("*** rest".into(), 8)
        );
    }
    #[test]
    fn changed_buffer_restarts() {
        let (out, n) = redact_settled("日本語 値 tail", "unrelated ", false, &|s| {
            s.replace('値', "***")
        });
        assert_eq!(&out[..n], "日本語 *** ");
        assert_eq!(&out[n..], "tail");
    }
    #[test]
    fn no_new_text_does_not_invoke_filter() {
        let (out, n) = redact_settled("一行目\nabc", "一行目\n", false, &|_| panic!());
        assert_eq!(&out[n..], "abc");
    }
    #[test]
    fn long_settled_prefix_is_not_rescanned() {
        let prefix = "既読の行\n".repeat(500);
        let text = format!("{prefix}続き ");
        let scanned = Cell::new(0);
        let (out, n) = redact_settled(&text, &prefix, false, &|s| {
            scanned.set(scanned.get() + s.len());
            s.to_owned()
        });
        assert_eq!(out, text);
        assert_eq!(n, text.len());
        assert_eq!(scanned.get(), "続き ".len());
    }
    #[test]
    fn stable_mask() {
        assert_eq!(
            redact_to_fixpoint("first", &|s| match s {
                "first" => "second",
                "second" => "***",
                s => s,
            }
            .into()),
            "***"
        );
    }
}

mod preview_delivery {
    use super::*;
    use amateras_agent::gateway::{
        stream_consumer::{GatewayStreamConsumer, StreamConsumerConfig},
        stream_consumer_transport::{Delivery, Frame, Mode, StreamHost},
    };
    #[derive(Default)]
    struct Host(Vec<String>);
    impl StreamHost for Host {
        fn dispatch(&mut self, f: Frame<'_>) -> Value {
            self.0.push(f.content.into());
            json!({"success":true,"message_id":"m"})
        }
        fn redact(&self, text: &str) -> String {
            text.replace("alpha beta", "***")
                .replace("marker", "済")
                .replace("+81 3 1234 5678", "***")
                .replace("opaque", "***")
        }
    }
    fn consumer(mode: Mode) -> GatewayStreamConsumer {
        GatewayStreamConsumer::new(StreamConsumerConfig {
            mode,
            cursor: String::new(),
            ..Default::default()
        })
    }
    #[test]
    fn do_not_publish_after_context_rewrites() {
        for mode in [Mode::Draft, Mode::Edit, Mode::Native] {
            let mut c = consumer(mode);
            let mut h = Host::default();
            c.on_delta("alpha ");
            assert_eq!(c.flush(&mut h, 1., true), Delivery::Sent);
            c.on_delta("beta more ");
            assert_eq!(c.flush(&mut h, 2., true), Delivery::Buffered);
            assert_eq!(h.0, ["alpha"]);
            assert_eq!(c.finish(&mut h, None, 3.), Delivery::Sent);
            assert_eq!(h.0.last().unwrap(), "*** more");
        }
    }
    #[test]
    fn unicode_length_changes_and_unfinished_tail() {
        let mut c = consumer(Mode::Edit);
        let mut h = Host::default();
        c.on_delta("説明です marker 残");
        assert_eq!(c.flush(&mut h, 1., true), Delivery::Sent);
        c.on_delta("り marker 終");
        assert_eq!(c.flush(&mut h, 2., true), Delivery::Sent);
        assert_eq!(c.finish(&mut h, None, 3.), Delivery::Sent);
        assert_eq!(
            h.0,
            [
                "説明です 済",
                "説明です 済 残り 済",
                "説明です 済 残り 済 終"
            ]
        );
    }
    #[test]
    fn phone_is_held_until_complete() {
        let mut c = consumer(Mode::Edit);
        let mut h = Host::default();
        for part in ["call +81 ", "3 ", "1234 ", "5678"] {
            c.on_delta(part);
            assert_eq!(c.flush(&mut h, 1., true), Delivery::Buffered);
        }
        assert!(h.0.is_empty());
        assert_eq!(c.finish(&mut h, None, 2.), Delivery::Sent);
        assert_eq!(h.0, ["call ***"]);
    }
    #[test]
    fn reset_after_segment_break() {
        let mut c = consumer(Mode::Edit);
        let mut h = Host::default();
        c.on_delta("long first segment marker ");
        c.flush(&mut h, 1., true);
        assert_eq!(c.on_segment_break(&mut h, 2.), Delivery::Sent);
        c.on_delta("next ");
        assert_eq!(c.flush(&mut h, 3., true), Delivery::Sent);
        assert_eq!(h.0.last().unwrap(), "next");
    }
    #[test]
    fn hidden_and_masked_content_stay_out_of_frames() {
        let mut c = consumer(Mode::Native);
        let mut h = Host::default();
        for part in ["<thi", "nk>hidden</think>", "visible opa", "que ", "tail"] {
            c.on_delta(part);
            c.flush(&mut h, 1., true);
        }
        assert_eq!(c.finish(&mut h, None, 2.), Delivery::Sent);
        assert!(h
            .0
            .iter()
            .all(|s| !s.contains("hidden") && !s.contains("opa")));
        assert_eq!(h.0.last().unwrap(), "visible *** tail");
    }
    #[test]
    fn explicit_final_supersedes_held_tail() {
        let mut c = consumer(Mode::Edit);
        let mut h = Host::default();
        c.on_delta("Authorization: opaque ");
        assert_eq!(c.flush(&mut h, 0., true), Delivery::Buffered);
        assert_eq!(c.finish(&mut h, Some("final opaque"), 2.), Delivery::Sent);
        assert_eq!(h.0, ["final ***"]);
    }
}

mod delivery_fixture {
    use super::*;
    pub use amateras_agent::gateway::{
        stream_consumer::{GatewayStreamConsumer, StreamConsumerConfig},
        stream_consumer_transport::{Action, Delivery, Frame, Mode, StreamHost},
    };
    use std::collections::VecDeque;
    pub struct Host {
        pub replies: VecDeque<Value>,
        pub frames: Vec<(Action, String, Value)>,
    }
    impl StreamHost for Host {
        fn dispatch(&mut self, f: Frame<'_>) -> Value {
            self.frames.push((f.action, f.content.into(), f.metadata));
            self.replies
                .pop_front()
                .unwrap_or_else(|| json!({"success":true,"message_id":self.frames.len()+20}))
        }
        fn redact(&self, s: &str) -> String {
            s.into()
        }
    }
    pub fn partial(text: &str) -> Value {
        json!({"success":false,"message_id":1,"raw_response":{"partial_overflow":true,"delivered_prefix":text,"delivered_message_ids":["1","2"],"last_message_id":2}})
    }
    pub fn setup(replies: Vec<Value>, cfg: StreamConsumerConfig) -> (GatewayStreamConsumer, Host) {
        let mut c = GatewayStreamConsumer::new(cfg);
        c.transport.reply_to = Some("initial".into());
        c.transport.metadata = json!({"topic":"x"});
        (
            c,
            Host {
                replies: replies.into(),
                frames: vec![],
            },
        )
    }
}
mod prefix_receipts {
    use super::{delivery_fixture::*, *};
    #[test]
    fn confirmed_mid_word_failure_only_sends_remaining_bytes() {
        let (mut c, mut h) = setup(vec![partial("日本語の途")], Default::default());
        assert_eq!(
            c.finish(&mut h, Some("日本語の途中です"), 0.),
            Delivery::Sent
        );
        assert_eq!(h.frames.len(), 2);
        assert_eq!(h.frames[1].1, "中です");
        assert_eq!(h.frames[0].2["reply_to_message_id"], "initial");
        assert!(h.frames[1].2["reply_to_message_id"].is_null());
        assert_eq!(h.frames[1].2["topic"], "x");
        assert_eq!(c.transport.ceiling.opened(), 3);
        assert!(c.has_durably_delivered_text("日本語の途中です", &h));
        assert_eq!(c.finish(&mut h, None, 3.), Delivery::Sent);
        assert_eq!(h.frames.len(), 2);
    }
    #[test]
    fn fully_confirmed_frame_has_no_suffix() {
        let (mut c, mut h) = setup(vec![partial("answered")], Default::default());
        assert_eq!(c.finish(&mut h, Some("answered"), 0.), Delivery::Sent);
        assert_eq!(h.frames.len(), 1);
        assert_eq!(c.transport.ceiling.opened(), 2);
    }
    #[test]
    fn never_guess_an_invalid_prefix() {
        for head in ["", " ", "wrong", "answer plus more"] {
            let (mut c, mut h) = setup(vec![partial(head)], Default::default());
            assert_eq!(c.finish(&mut h, Some("answer"), 0.), Delivery::Uncertain);
            assert_eq!(c.resume(&mut h, 1.), Delivery::Uncertain);
            assert_eq!(h.frames.len(), 1);
            assert!(!c.final_response_sent());
        }
    }
    #[test]
    fn ambiguity_and_decline_take_precedence() {
        for (key, status) in [
            ("delivery_uncertain", Delivery::Uncertain),
            ("ambiguous", Delivery::Uncertain),
            ("egress_declined", Delivery::Declined),
        ] {
            let mut r = partial("start");
            r["raw_response"][key] = true.into();
            let (mut c, mut h) = setup(vec![r], Default::default());
            assert_eq!(c.finish(&mut h, Some("start end"), 0.), status);
            assert_eq!(c.finish(&mut h, None, 1.), status);
            assert_eq!(h.frames.len(), 1);
        }
    }
    #[test]
    fn timeout_requires_explicit_receipt() {
        for certain in [false, true] {
            let mut r = partial("start");
            r["error"] = "timeout".into();
            if certain {
                r["raw_response"]["delivery_uncertain"] = false.into();
            }
            let (mut c, mut h) = setup(vec![r], Default::default());
            assert_eq!(
                c.finish(&mut h, Some("start end"), 0.),
                if certain {
                    Delivery::Sent
                } else {
                    Delivery::Uncertain
                }
            );
            assert_eq!(h.frames.len(), if certain { 2 } else { 1 });
        }
    }
    #[test]
    fn repeated_partial_sends_yield_with_tail_queued() {
        let (mut c, mut h) = setup(vec![partial("a"), partial("b")], Default::default());
        assert_eq!(c.finish(&mut h, Some("abcd"), 0.), Delivery::Buffered);
        assert!(!c.final_response_sent());
        assert_eq!(h.frames.len(), 2);
        assert_eq!(h.frames[1].1, "bcd");
        assert_eq!(c.resume(&mut h, 2.), Delivery::Sent);
        assert_eq!(h.frames[2].1, "cd");
        assert!(c.final_response_sent());
    }
    #[test]
    fn receipt_without_ids_counts_one() {
        let (mut c, mut h) = setup(
            vec![json!({"raw_response":{"partial_overflow":true,"delivered_prefix":"head"}})],
            Default::default(),
        );
        assert_eq!(c.finish(&mut h, Some("head tail"), 0.), Delivery::Sent);
        assert_eq!(c.transport.ceiling.opened(), 2);
    }
}

mod tail_delivery {
    use super::{delivery_fixture::*, *};
    #[test]
    fn preview_receipt_keeps_last_id_and_adopts_only_confirmed_head() {
        for mode in [Mode::Edit, Mode::Native] {
            let (mut c, mut h) = setup(
                vec![partial("start of a wo")],
                StreamConsumerConfig {
                    mode,
                    ..Default::default()
                },
            );
            c.on_delta("start of a word ");
            assert_eq!(c.flush(&mut h, 0., true), Delivery::Buffered);
            assert_eq!(c.transport.message_id.as_deref(), Some("2"));
            assert_eq!(c.transport.mode, Mode::Buffered);
            c.on_delta("and more");
            assert_eq!(c.finish(&mut h, None, 2.), Delivery::Sent);
            assert_eq!(h.frames[1].1, "rd and more");
            assert!(h.frames[1].2["reply_to_message_id"].is_null());
        }
    }
    #[test]
    fn replacement_answer_is_threaded_once() {
        let (mut c, mut h) = setup(vec![partial("first")], Default::default());
        c.on_delta("first draft ");
        c.flush(&mut h, 0., true);
        assert_eq!(c.finish(&mut h, Some("replacement"), 1.), Delivery::Sent);
        assert_eq!(h.frames[1].1, "replacement");
        assert_eq!(h.frames[1].2["reply_to_message_id"], "initial");
    }
    #[test]
    fn overflow_to_file_contains_only_tail() {
        let (mut c, mut h) = setup(
            vec![partial("first ")],
            StreamConsumerConfig {
                reply_cap: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(c.finish(&mut h, Some("first rest"), 0.), Delivery::Sent);
        assert_eq!(h.frames[1].0, Action::File);
        assert_eq!(h.frames[1].1, "rest");
        assert!(h.frames[1].2["reply_to_message_id"].is_null());
    }
    #[test]
    fn failed_file_returns_to_same_tail() {
        let (mut c, mut h) = setup(
            vec![
                partial("first "),
                json!({"success":false,"error":"file unavailable"}),
            ],
            StreamConsumerConfig {
                reply_cap: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(c.finish(&mut h, Some("first rest"), 0.), Delivery::Sent);
        assert_eq!(h.frames.len(), 3);
        assert_eq!(h.frames[1].0, Action::File);
        assert_eq!(h.frames[2].0, Action::Send);
        assert_eq!(h.frames[2].1, "rest");
        assert!(c.transport.ceiling.handoff_failed);
    }
    #[test]
    fn delay_does_not_readdress_the_first_part() {
        let (mut c, mut h) = setup(
            vec![
                partial("one "),
                json!({"success":false,"status":429,"retry_after":2}),
            ],
            Default::default(),
        );
        assert_eq!(c.finish(&mut h, Some("one two"), 0.), Delivery::RetryAt(2.));
        assert_eq!(c.resume(&mut h, 1.), Delivery::RetryAt(2.));
        assert_eq!(h.frames.len(), 2);
        assert_eq!(c.resume(&mut h, 2.), Delivery::Sent);
        assert_eq!(h.frames[2].1, "two");
        assert!(h.frames[2].2["reply_to_message_id"].is_null());
    }
    #[test]
    fn split_frames_keep_later_chunks() {
        let text = "abcdefghijklmnop".repeat(14);
        let cfg = StreamConsumerConfig {
            message_limit: 64,
            ..Default::default()
        };
        let (mut c, mut h) = setup(vec![], cfg);
        assert_eq!(c.finish(&mut h, Some(&text), 0.), Delivery::Sent);
        let expected = h.frames;
        assert!(expected.len() > 2);
        let head = &expected[1].1[..4];
        let (mut c, mut h) = setup(
            vec![json!({"success":true,"message_id":"first"}), partial(head)],
            StreamConsumerConfig {
                message_limit: 64,
                ..Default::default()
            },
        );
        assert_eq!(c.finish(&mut h, Some(&text), 0.), Delivery::Sent);
        assert_eq!(h.frames[2].1, expected[1].1[4..]);
        assert_eq!(h.frames[3..], expected[2..]);
        assert!(h
            .frames
            .iter()
            .skip(1)
            .all(|f| f.2["reply_to_message_id"].is_null()));
    }
    #[test]
    fn capped_partial_file_failure_preserves_all_remaining_chunks() {
        let text = "abcdefghijklmnop".repeat(14);
        let config = |reply_cap| StreamConsumerConfig {
            message_limit: 64,
            reply_cap,
            ..Default::default()
        };
        let (mut first, mut normal) = setup(vec![], config(None));
        assert_eq!(first.finish(&mut normal, Some(&text), 0.), Delivery::Sent);
        let expected = normal.frames;
        assert!(expected.len() > 2);
        let (mut c, mut h) = setup(
            vec![
                partial(&expected[0].1[..4]),
                json!({"success":false,"error":"file unavailable"}),
            ],
            config(Some(expected.len())),
        );
        assert_eq!(c.finish(&mut h, Some(&text), 0.), Delivery::Sent);
        assert_eq!(h.frames[1].0, Action::File);
        assert!(h.frames[1].1.ends_with(&expected.last().unwrap().1));
        assert_eq!(h.frames[2].1, expected[0].1[4..]);
        assert_eq!(h.frames[3..], expected[1..]);
    }
    #[test]
    fn next_segment_recovers_reply_anchor() {
        let (mut c, mut h) = setup(vec![partial("first ")], Default::default());
        c.on_delta("first answer");
        assert_eq!(c.on_segment_break(&mut h, 0.), Delivery::Sent);
        assert_eq!(c.finish(&mut h, Some("next answer"), 1.), Delivery::Sent);
        assert_eq!(h.frames[2].2["reply_to_message_id"], "initial");
    }
}
