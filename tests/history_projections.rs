use amateras_agent::{
    agent::turn_context::PRE_LLM_BLOCK_WITHHELD_PROMPT as BLOCK,
    session_rules::turns::{split_user_originated_turn as split, typed_prompt_content},
};
use serde_json::{json, Value};
const END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const HEADER: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const DELIM: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
mod carrier {
    use super::*;
    fn check(layout: &str, shape: &str, kind: &str, flag: impl Into<Value>) {
        let suffix = layout == "suffix";
        let text = if suffix {
            format!("{HEADER}  質問 {DELIM}  summary{END}omitted")
        } else {
            format!("summary{END}  質問")
        };
        let image = json!({"type":"image_url","image_url":{"url":"asset"}});
        let (content, expected) = match shape {
            "plain" => (json!(text), json!("質問")),
            "list" => (
                json!([text]),
                if suffix {
                    json!(["質問 "])
                } else {
                    json!(["質問"])
                },
            ),
            "block" => (
                json!([{"type":"text","text":text}]),
                json!([{"type":"text","text":if suffix{"質問 "}else{"質問"}}]),
            ),
            "separate" if suffix => (
                json!([HEADER, "質問", format!("{DELIM}summary{END}")]),
                json!(["質問"]),
            ),
            "separate" => (json!([format!("summary{END}"), "質問"]), json!(["質問"])),
            _ if suffix => (
                json!([HEADER, image, format!("{DELIM}summary{END}"), "discard"]),
                json!([image]),
            ),
            _ => (json!([format!("summary{END}"), image]), json!([image])),
        };
        let mut row = json!({"role":"user","content":content,"timestamp":4,"_row_id":123,"_compressed_summary":flag.into(),"_compressed_summary_has_user_turn":1,"api_content":"stale","display_metadata":{"presentation":"ok","reactions":[1],"private":32}});
        if kind != "missing" {
            row["display_kind"] = json!(if kind == "empty" { "" } else { kind })
        }
        let snapshot = row.clone();
        let (h, l) = split(&row);
        assert_eq!(row, snapshot);
        let h = h.unwrap();
        assert_eq!(h["display_kind"], "hidden");
        assert_eq!(h["timestamp"], 4);
        assert_eq!(h["_compressed_summary_has_user_turn"], true);
        assert!(h.get("display_metadata").is_none());
        let summary = format!("summary{END}");
        assert_eq!(
            h["content"],
            match shape {
                "plain" => json!(summary),
                "block" => json!([{"type":"text","text":summary}]),
                _ => json!([summary]),
            }
        );
        if kind == "event" {
            assert!(l.is_none());
            return;
        }
        assert_eq!(
            l.unwrap(),
            json!({"role":"user","content":expected,"timestamp":4,"display_metadata":{"presentation":"ok","reactions":[1]}})
        );
    }
    #[test]
    fn carrier_legacy_plain_hidden_boolean() {
        check("legacy", "plain", "hidden", true)
    }
    #[test]
    fn carrier_legacy_plain_hidden_numeric() {
        check("legacy", "plain", "hidden", 1)
    }
    #[test]
    fn carrier_legacy_plain_empty_boolean() {
        check("legacy", "plain", "empty", true)
    }
    #[test]
    fn carrier_legacy_plain_empty_numeric() {
        check("legacy", "plain", "empty", 1)
    }
    #[test]
    fn carrier_legacy_plain_missing_boolean() {
        check("legacy", "plain", "missing", true)
    }
    #[test]
    fn carrier_legacy_plain_missing_numeric() {
        check("legacy", "plain", "missing", 1)
    }
    #[test]
    fn carrier_legacy_plain_event_boolean() {
        check("legacy", "plain", "event", true)
    }
    #[test]
    fn carrier_legacy_plain_event_numeric() {
        check("legacy", "plain", "event", 1)
    }
    #[test]
    fn carrier_legacy_list_hidden_boolean() {
        check("legacy", "list", "hidden", true)
    }
    #[test]
    fn carrier_legacy_list_hidden_numeric() {
        check("legacy", "list", "hidden", 1)
    }
    #[test]
    fn carrier_legacy_list_empty_boolean() {
        check("legacy", "list", "empty", true)
    }
    #[test]
    fn carrier_legacy_list_empty_numeric() {
        check("legacy", "list", "empty", 1)
    }
    #[test]
    fn carrier_legacy_list_missing_boolean() {
        check("legacy", "list", "missing", true)
    }
    #[test]
    fn carrier_legacy_list_missing_numeric() {
        check("legacy", "list", "missing", 1)
    }
    #[test]
    fn carrier_legacy_list_event_boolean() {
        check("legacy", "list", "event", true)
    }
    #[test]
    fn carrier_legacy_list_event_numeric() {
        check("legacy", "list", "event", 1)
    }
    #[test]
    fn carrier_legacy_block_hidden_boolean() {
        check("legacy", "block", "hidden", true)
    }
    #[test]
    fn carrier_legacy_block_hidden_numeric() {
        check("legacy", "block", "hidden", 1)
    }
    #[test]
    fn carrier_legacy_block_empty_boolean() {
        check("legacy", "block", "empty", true)
    }
    #[test]
    fn carrier_legacy_block_empty_numeric() {
        check("legacy", "block", "empty", 1)
    }
    #[test]
    fn carrier_legacy_block_missing_boolean() {
        check("legacy", "block", "missing", true)
    }
    #[test]
    fn carrier_legacy_block_missing_numeric() {
        check("legacy", "block", "missing", 1)
    }
    #[test]
    fn carrier_legacy_block_event_boolean() {
        check("legacy", "block", "event", true)
    }
    #[test]
    fn carrier_legacy_block_event_numeric() {
        check("legacy", "block", "event", 1)
    }
    #[test]
    fn carrier_legacy_separate_hidden_boolean() {
        check("legacy", "separate", "hidden", true)
    }
    #[test]
    fn carrier_legacy_separate_hidden_numeric() {
        check("legacy", "separate", "hidden", 1)
    }
    #[test]
    fn carrier_legacy_separate_empty_boolean() {
        check("legacy", "separate", "empty", true)
    }
    #[test]
    fn carrier_legacy_separate_empty_numeric() {
        check("legacy", "separate", "empty", 1)
    }
    #[test]
    fn carrier_legacy_separate_missing_boolean() {
        check("legacy", "separate", "missing", true)
    }
    #[test]
    fn carrier_legacy_separate_missing_numeric() {
        check("legacy", "separate", "missing", 1)
    }
    #[test]
    fn carrier_legacy_separate_event_boolean() {
        check("legacy", "separate", "event", true)
    }
    #[test]
    fn carrier_legacy_separate_event_numeric() {
        check("legacy", "separate", "event", 1)
    }
    #[test]
    fn carrier_legacy_image_hidden_boolean() {
        check("legacy", "image", "hidden", true)
    }
    #[test]
    fn carrier_legacy_image_hidden_numeric() {
        check("legacy", "image", "hidden", 1)
    }
    #[test]
    fn carrier_legacy_image_empty_boolean() {
        check("legacy", "image", "empty", true)
    }
    #[test]
    fn carrier_legacy_image_empty_numeric() {
        check("legacy", "image", "empty", 1)
    }
    #[test]
    fn carrier_legacy_image_missing_boolean() {
        check("legacy", "image", "missing", true)
    }
    #[test]
    fn carrier_legacy_image_missing_numeric() {
        check("legacy", "image", "missing", 1)
    }
    #[test]
    fn carrier_legacy_image_event_boolean() {
        check("legacy", "image", "event", true)
    }
    #[test]
    fn carrier_legacy_image_event_numeric() {
        check("legacy", "image", "event", 1)
    }
    #[test]
    fn carrier_suffix_plain_hidden_boolean() {
        check("suffix", "plain", "hidden", true)
    }
    #[test]
    fn carrier_suffix_plain_hidden_numeric() {
        check("suffix", "plain", "hidden", 1)
    }
    #[test]
    fn carrier_suffix_plain_empty_boolean() {
        check("suffix", "plain", "empty", true)
    }
    #[test]
    fn carrier_suffix_plain_empty_numeric() {
        check("suffix", "plain", "empty", 1)
    }
    #[test]
    fn carrier_suffix_plain_missing_boolean() {
        check("suffix", "plain", "missing", true)
    }
    #[test]
    fn carrier_suffix_plain_missing_numeric() {
        check("suffix", "plain", "missing", 1)
    }
    #[test]
    fn carrier_suffix_plain_event_boolean() {
        check("suffix", "plain", "event", true)
    }
    #[test]
    fn carrier_suffix_plain_event_numeric() {
        check("suffix", "plain", "event", 1)
    }
    #[test]
    fn carrier_suffix_list_hidden_boolean() {
        check("suffix", "list", "hidden", true)
    }
    #[test]
    fn carrier_suffix_list_hidden_numeric() {
        check("suffix", "list", "hidden", 1)
    }
    #[test]
    fn carrier_suffix_list_empty_boolean() {
        check("suffix", "list", "empty", true)
    }
    #[test]
    fn carrier_suffix_list_empty_numeric() {
        check("suffix", "list", "empty", 1)
    }
    #[test]
    fn carrier_suffix_list_missing_boolean() {
        check("suffix", "list", "missing", true)
    }
    #[test]
    fn carrier_suffix_list_missing_numeric() {
        check("suffix", "list", "missing", 1)
    }
    #[test]
    fn carrier_suffix_list_event_boolean() {
        check("suffix", "list", "event", true)
    }
    #[test]
    fn carrier_suffix_list_event_numeric() {
        check("suffix", "list", "event", 1)
    }
    #[test]
    fn carrier_suffix_block_hidden_boolean() {
        check("suffix", "block", "hidden", true)
    }
    #[test]
    fn carrier_suffix_block_hidden_numeric() {
        check("suffix", "block", "hidden", 1)
    }
    #[test]
    fn carrier_suffix_block_empty_boolean() {
        check("suffix", "block", "empty", true)
    }
    #[test]
    fn carrier_suffix_block_empty_numeric() {
        check("suffix", "block", "empty", 1)
    }
    #[test]
    fn carrier_suffix_block_missing_boolean() {
        check("suffix", "block", "missing", true)
    }
    #[test]
    fn carrier_suffix_block_missing_numeric() {
        check("suffix", "block", "missing", 1)
    }
    #[test]
    fn carrier_suffix_block_event_boolean() {
        check("suffix", "block", "event", true)
    }
    #[test]
    fn carrier_suffix_block_event_numeric() {
        check("suffix", "block", "event", 1)
    }
    #[test]
    fn carrier_suffix_separate_hidden_boolean() {
        check("suffix", "separate", "hidden", true)
    }
    #[test]
    fn carrier_suffix_separate_hidden_numeric() {
        check("suffix", "separate", "hidden", 1)
    }
    #[test]
    fn carrier_suffix_separate_empty_boolean() {
        check("suffix", "separate", "empty", true)
    }
    #[test]
    fn carrier_suffix_separate_empty_numeric() {
        check("suffix", "separate", "empty", 1)
    }
    #[test]
    fn carrier_suffix_separate_missing_boolean() {
        check("suffix", "separate", "missing", true)
    }
    #[test]
    fn carrier_suffix_separate_missing_numeric() {
        check("suffix", "separate", "missing", 1)
    }
    #[test]
    fn carrier_suffix_separate_event_boolean() {
        check("suffix", "separate", "event", true)
    }
    #[test]
    fn carrier_suffix_separate_event_numeric() {
        check("suffix", "separate", "event", 1)
    }
    #[test]
    fn carrier_suffix_image_hidden_boolean() {
        check("suffix", "image", "hidden", true)
    }
    #[test]
    fn carrier_suffix_image_hidden_numeric() {
        check("suffix", "image", "hidden", 1)
    }
    #[test]
    fn carrier_suffix_image_empty_boolean() {
        check("suffix", "image", "empty", true)
    }
    #[test]
    fn carrier_suffix_image_empty_numeric() {
        check("suffix", "image", "empty", 1)
    }
    #[test]
    fn carrier_suffix_image_missing_boolean() {
        check("suffix", "image", "missing", true)
    }
    #[test]
    fn carrier_suffix_image_missing_numeric() {
        check("suffix", "image", "missing", 1)
    }
    #[test]
    fn carrier_suffix_image_event_boolean() {
        check("suffix", "image", "event", true)
    }
    #[test]
    fn carrier_suffix_image_event_numeric() {
        check("suffix", "image", "event", 1)
    }
}
mod origin {
    use super::*;
    fn check(role: &str, kind: &str, case: &str) {
        let content = match case {
            "blank" => json!("  "),
            "media" => json!([{"type":"image"}]),
            "summary" => json!("[CONTEXT SUMMARY]: old"),
            _ => json!("hello"),
        };
        let row = json!({"role":role,"display_kind":if kind=="empty"{""}else{kind},"content":content,"display_metadata":{"model_only":case=="model"}});
        let (h, l) = split(&row);
        assert_eq!(h.is_some(), role == "user" && case == "summary");
        assert_eq!(
            l.is_some(),
            role == "user" && matches!(kind, "steer" | "empty") && matches!(case, "media" | "ask")
        );
    }
    #[test]
    fn origin_user_steer_blank() {
        check("user", "steer", "blank")
    }
    #[test]
    fn origin_user_steer_media() {
        check("user", "steer", "media")
    }
    #[test]
    fn origin_user_steer_ask() {
        check("user", "steer", "ask")
    }
    #[test]
    fn origin_user_steer_model() {
        check("user", "steer", "model")
    }
    #[test]
    fn origin_user_steer_summary() {
        check("user", "steer", "summary")
    }
    #[test]
    fn origin_user_hidden_blank() {
        check("user", "hidden", "blank")
    }
    #[test]
    fn origin_user_hidden_media() {
        check("user", "hidden", "media")
    }
    #[test]
    fn origin_user_hidden_ask() {
        check("user", "hidden", "ask")
    }
    #[test]
    fn origin_user_hidden_model() {
        check("user", "hidden", "model")
    }
    #[test]
    fn origin_user_hidden_summary() {
        check("user", "hidden", "summary")
    }
    #[test]
    fn origin_user_notice_blank() {
        check("user", "notice", "blank")
    }
    #[test]
    fn origin_user_notice_media() {
        check("user", "notice", "media")
    }
    #[test]
    fn origin_user_notice_ask() {
        check("user", "notice", "ask")
    }
    #[test]
    fn origin_user_notice_model() {
        check("user", "notice", "model")
    }
    #[test]
    fn origin_user_notice_summary() {
        check("user", "notice", "summary")
    }
    #[test]
    fn origin_user_empty_blank() {
        check("user", "empty", "blank")
    }
    #[test]
    fn origin_user_empty_media() {
        check("user", "empty", "media")
    }
    #[test]
    fn origin_user_empty_ask() {
        check("user", "empty", "ask")
    }
    #[test]
    fn origin_user_empty_model() {
        check("user", "empty", "model")
    }
    #[test]
    fn origin_user_empty_summary() {
        check("user", "empty", "summary")
    }
    #[test]
    fn origin_assistant_steer_blank() {
        check("assistant", "steer", "blank")
    }
    #[test]
    fn origin_assistant_steer_media() {
        check("assistant", "steer", "media")
    }
    #[test]
    fn origin_assistant_steer_ask() {
        check("assistant", "steer", "ask")
    }
    #[test]
    fn origin_assistant_steer_model() {
        check("assistant", "steer", "model")
    }
    #[test]
    fn origin_assistant_steer_summary() {
        check("assistant", "steer", "summary")
    }
    #[test]
    fn origin_assistant_hidden_blank() {
        check("assistant", "hidden", "blank")
    }
    #[test]
    fn origin_assistant_hidden_media() {
        check("assistant", "hidden", "media")
    }
    #[test]
    fn origin_assistant_hidden_ask() {
        check("assistant", "hidden", "ask")
    }
    #[test]
    fn origin_assistant_hidden_model() {
        check("assistant", "hidden", "model")
    }
    #[test]
    fn origin_assistant_hidden_summary() {
        check("assistant", "hidden", "summary")
    }
    #[test]
    fn origin_assistant_notice_blank() {
        check("assistant", "notice", "blank")
    }
    #[test]
    fn origin_assistant_notice_media() {
        check("assistant", "notice", "media")
    }
    #[test]
    fn origin_assistant_notice_ask() {
        check("assistant", "notice", "ask")
    }
    #[test]
    fn origin_assistant_notice_model() {
        check("assistant", "notice", "model")
    }
    #[test]
    fn origin_assistant_notice_summary() {
        check("assistant", "notice", "summary")
    }
    #[test]
    fn origin_assistant_empty_blank() {
        check("assistant", "empty", "blank")
    }
    #[test]
    fn origin_assistant_empty_media() {
        check("assistant", "empty", "media")
    }
    #[test]
    fn origin_assistant_empty_ask() {
        check("assistant", "empty", "ask")
    }
    #[test]
    fn origin_assistant_empty_model() {
        check("assistant", "empty", "model")
    }
    #[test]
    fn origin_assistant_empty_summary() {
        check("assistant", "empty", "summary")
    }
    #[test]
    fn origin_system_steer_blank() {
        check("system", "steer", "blank")
    }
    #[test]
    fn origin_system_steer_media() {
        check("system", "steer", "media")
    }
    #[test]
    fn origin_system_steer_ask() {
        check("system", "steer", "ask")
    }
    #[test]
    fn origin_system_steer_model() {
        check("system", "steer", "model")
    }
    #[test]
    fn origin_system_steer_summary() {
        check("system", "steer", "summary")
    }
    #[test]
    fn origin_system_hidden_blank() {
        check("system", "hidden", "blank")
    }
    #[test]
    fn origin_system_hidden_media() {
        check("system", "hidden", "media")
    }
    #[test]
    fn origin_system_hidden_ask() {
        check("system", "hidden", "ask")
    }
    #[test]
    fn origin_system_hidden_model() {
        check("system", "hidden", "model")
    }
    #[test]
    fn origin_system_hidden_summary() {
        check("system", "hidden", "summary")
    }
    #[test]
    fn origin_system_notice_blank() {
        check("system", "notice", "blank")
    }
    #[test]
    fn origin_system_notice_media() {
        check("system", "notice", "media")
    }
    #[test]
    fn origin_system_notice_ask() {
        check("system", "notice", "ask")
    }
    #[test]
    fn origin_system_notice_model() {
        check("system", "notice", "model")
    }
    #[test]
    fn origin_system_notice_summary() {
        check("system", "notice", "summary")
    }
    #[test]
    fn origin_system_empty_blank() {
        check("system", "empty", "blank")
    }
    #[test]
    fn origin_system_empty_media() {
        check("system", "empty", "media")
    }
    #[test]
    fn origin_system_empty_ask() {
        check("system", "empty", "ask")
    }
    #[test]
    fn origin_system_empty_model() {
        check("system", "empty", "model")
    }
    #[test]
    fn origin_system_empty_summary() {
        check("system", "empty", "summary")
    }
    #[test]
    fn origin_tool_steer_blank() {
        check("tool", "steer", "blank")
    }
    #[test]
    fn origin_tool_steer_media() {
        check("tool", "steer", "media")
    }
    #[test]
    fn origin_tool_steer_ask() {
        check("tool", "steer", "ask")
    }
    #[test]
    fn origin_tool_steer_model() {
        check("tool", "steer", "model")
    }
    #[test]
    fn origin_tool_steer_summary() {
        check("tool", "steer", "summary")
    }
    #[test]
    fn origin_tool_hidden_blank() {
        check("tool", "hidden", "blank")
    }
    #[test]
    fn origin_tool_hidden_media() {
        check("tool", "hidden", "media")
    }
    #[test]
    fn origin_tool_hidden_ask() {
        check("tool", "hidden", "ask")
    }
    #[test]
    fn origin_tool_hidden_model() {
        check("tool", "hidden", "model")
    }
    #[test]
    fn origin_tool_hidden_summary() {
        check("tool", "hidden", "summary")
    }
    #[test]
    fn origin_tool_notice_blank() {
        check("tool", "notice", "blank")
    }
    #[test]
    fn origin_tool_notice_media() {
        check("tool", "notice", "media")
    }
    #[test]
    fn origin_tool_notice_ask() {
        check("tool", "notice", "ask")
    }
    #[test]
    fn origin_tool_notice_model() {
        check("tool", "notice", "model")
    }
    #[test]
    fn origin_tool_notice_summary() {
        check("tool", "notice", "summary")
    }
    #[test]
    fn origin_tool_empty_blank() {
        check("tool", "empty", "blank")
    }
    #[test]
    fn origin_tool_empty_media() {
        check("tool", "empty", "media")
    }
    #[test]
    fn origin_tool_empty_ask() {
        check("tool", "empty", "ask")
    }
    #[test]
    fn origin_tool_empty_model() {
        check("tool", "empty", "model")
    }
    #[test]
    fn origin_tool_empty_summary() {
        check("tool", "empty", "summary")
    }
}

#[test]
fn withheld_prompt_is_literal() {
    let row = json!({"display_metadata":{"withheld_prompt":"original"}});
    let parts = json!([{"text":BLOCK},{"type":"image"},BLOCK,{"text":format!("prefix{BLOCK}")}]);
    let mut expected = parts.clone();
    expected[0]["text"] = json!("original");
    expected[3]["text"] = json!("prefixoriginal");
    assert_eq!(typed_prompt_content(&parts, &row), expected);
    assert_eq!(typed_prompt_content(&json!(BLOCK), &row), "original");
    assert_eq!(typed_prompt_content(&parts, &json!({})), parts);
}

#[test]
fn legacy_ordered_blocks() {
    let row = json!({"role":"user","_compressed_summary":true,"content":["first",HEADER,{"text":"second"},format!("{DELIM}summary")],"codex_message_items":["stale"],"anthropic_content_blocks":[{"type":"text","text":"stale"}]});
    let (_, live) = split(&row);
    let live = live.unwrap();
    assert_eq!(live["content"], json!(["first",{"text":"second"}]));
    assert!(live.get("codex_message_items").is_none());
    assert_eq!(live["anthropic_content_blocks"][0]["text"], "first\nsecond");
}
#[test]
fn repeated_placeholder_in_one_string() {
    let row = json!({"display_metadata":{"withheld_prompt":"a"}});
    assert_eq!(
        typed_prompt_content(&json!(format!("{BLOCK} and {BLOCK}")), &row),
        "a and a"
    );
}
