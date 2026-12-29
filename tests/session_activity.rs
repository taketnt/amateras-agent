use amateras_agent::session_rules::{
    activity::*, session_ids::*, timestamps::*, turn_spans::*, user_provenance::*,
};
use serde_json::{json, Value};

#[test]
fn known_layouts_include_legacy_and_generated_ids() {
    for id in [
        "20261228_010203_example",
        "cron_job-1_20260531_000000",
        "cron_team_x.y_20260531_000000",
        "bg_132300_abcdef",
        "bg_ff00ff",
        "room_0123456789abcdef0123456789abcdef",
        "api_123456789_01234567",
        "api-0123456789abcdef",
        "run_0123456789abcdef0123456789abcdef",
        "01234567-89ab-4def-9123-123456789012",
    ] {
        assert!(is_known_session_id(id), "{id}")
    }
    for id in [
        "",
        "abc",
        "cron_-a_20260531_000000",
        "cron_あ_20260531_000000",
        "bg_abcdefg",
        "bg_ABCDEF",
        "api_12345678_01234567",
        "01234567-89ab-3def-9123-123456789012",
        "01234567-89ab-4def-7123-123456789012",
    ] {
        assert!(!is_known_session_id(id), "{id}")
    }
}
#[test]
fn minted_ids_roundtrip() {
    for n in [DEFAULT_HEX_LEN, 8, 12, 32] {
        let id = new_session_id(Some("20261228_010203"), n).unwrap();
        assert!(id.starts_with("20261228_010203_") && is_known_session_id(&id));
        assert_eq!(id.len(), 16 + n);
        if n == 32 {
            assert_eq!(id.as_bytes()[28], b'4');
            assert!(b"89ab".contains(&id.as_bytes()[32]));
        }
    }
    assert!(is_known_session_id(&new_session_id(None, 6).unwrap()));
    assert!(new_session_id(Some("not-a-stamp"), 6).is_err());
}

#[test]
fn timestamp_prefixes_do_not_strip_message_body() {
    assert_eq!(
        strip_leading_timestamp_prefixes(
            "[Tue 2026-04-28 13:40:53 CEST] \n[2026-04-13T17:02:06+0200]  猫"
        ),
        "猫"
    );
    assert_eq!(
        strip_leading_timestamp_prefixes("[Thu 2026-01-01 00:00:00]text"),
        "text"
    );
    for raw in [
        " [2026-05-06T12:00]foo",
        "[2026-05-06T]",
        "[Tue 2026-04-28 13:40:53 x\ny]foo",
        "[TUE 2026-04-28 13:40:53]",
        "[text]",
    ] {
        assert_eq!(strip_leading_timestamp_prefixes(raw), raw)
    }
}
#[test]
fn active_window_and_unicode_budget() {
    assert!(session_is_active(&Value::Null, &json!(0.1), 300.0));
    assert!(!session_is_active(&Value::Null, &json!(0), 300.0));
    assert!(!session_is_active(&Value::Null, &json!(true), 1.0));
    assert!(!session_is_active(&json!(0), &json!(100), 101.0));
    assert_eq!(
        bound_activity_description(Some(&"猫".repeat(121))),
        format!("{}…", "猫".repeat(119))
    );
    assert_eq!(
        bound_activity_description(Some(&"😀".repeat(120)))
            .chars()
            .count(),
        120
    );
    assert_eq!(
        normalize_activity_provenance(Some(" agent.compression_cooldown ")).as_str(),
        "agent.compression_cooldown"
    );
    assert_eq!(
        normalize_activity_provenance(Some("other")),
        ActivityProvenance::Unknown
    );
}
fn merged() -> Value {
    json!({"role":"user","content":"猫😀\n\nabc","_merged_turn_spans":[["a",2],["b",3]],"_merged_durable_rows":2})
}
#[test]
fn splice_preserves_utf8_and_drops_empty_parts() {
    let m = merged();
    assert!(holds_only_durable_turns(&m));
    let s = m["content"].as_str().unwrap();
    assert_eq!(span_texts(&m, s).unwrap(), ["猫😀", "abc"]);
    assert_eq!(
        splice_turn_constituent(&m, s, "犬", "b").unwrap(),
        ("猫😀\n\n犬".into(), json!([["a", 2], ["b", 1]]))
    );
    assert_eq!(
        splice_turn_constituent(&m, s, "", "a").unwrap(),
        ("abc".into(), json!([["b", 3]]))
    );
}
#[test]
fn invalid_or_ambiguous_layout() {
    let mut m = merged();
    for bad in [
        json!([]),
        json!([["a", true]]),
        json!([[1, 7]]),
        json!([["a", 1], ["b", 4]]),
        json!([["a", u64::MAX]]),
    ] {
        m[MERGED_TURN_SPANS] = bad;
        assert!(span_texts(&m, m["content"].as_str().unwrap()).is_none())
    }
    m[MERGED_TURN_SPANS] = json!([["a", 2], ["a", 3]]);
    assert!(splice_turn_constituent(&m, m["content"].as_str().unwrap(), "x", "a").is_none());
    assert!(!holds_only_durable_turns(&m));
    assert_eq!(
        constituents(
            &json!({"message_uid":"X","_absorbed_message_uids":["Y"]}),
            "猫"
        ),
        json!([[null, 1]])
    );
}
#[test]
fn local_edits_preserve_layout_but_cross_boundary_edits_discard_it() {
    let mut m = merged();
    m["api_content"] = json!("old");
    m["codex_message_items"] = json!([]);
    rewrite_user_content(&mut m, json!("猫😀\n\nX"));
    assert_eq!(m[MERGED_TURN_SPANS], json!([["a", 2], ["b", 1]]));
    assert!(m.get("api_content").is_none() && m.get("codex_message_items").is_none());
    rewrite_user_content(&mut m, json!("猫X"));
    assert!(m.get(MERGED_TURN_SPANS).is_none());
}
fn classify(v: &Value) -> UserRowProvenance {
    classify_user_row_provenance(
        v,
        |row| row["summary"] == true,
        |v| v.as_str().unwrap_or("").to_owned(),
        |s| s.starts_with("auto"),
    )
}
#[test]
fn explicit_provenance_beats_legacy_runtime_heuristics() {
    let mut v = json!({"role":"user","content":"auto","display_kind":"process_complete"});
    assert!(classify(&v).is_synthetic);
    v["display_metadata"] = json!({"presentation":"user"});
    let info = classify(&v);
    assert!(info.explicit_user && !info.is_synthetic);
    assert_eq!(info.human_text, "auto");
    v["summary"] = true.into();
    assert!(classify(&v).is_summary);
    v["role"] = "assistant".into();
    assert_eq!(classify(&v), UserRowProvenance::default());
}
#[test]
fn projection_fallback_and_delegation() {
    let v = json!({"role":"user","content":"auto\n\nhello","_merged_turn_prefix":"auto"});
    let info = classify(&v);
    assert_eq!(info.human_text, "hello");
    assert!(info.has_merged_human);
    let d = json!({"content":" [2026-04-13T17:02:06+0200] [ASYNC DELEGATION result]"});
    assert!(!can_fold_user_sources(&d, &v, |_| false));
    let mut target = json!({"display_kind":"model_switch","_row_id":1,"persisted":true});
    reconcile_merged_display_identity(&mut target, &json!({"_row_id":2}), "persisted");
    assert_eq!(target, json!({"_row_id":2,"_absorbed_row_ids":[1]}));
}

#[test]
fn rewriting_preserves_ordered_thinking_and_removes_unrepresentable_blocks() {
    let mut m = json!({"content":"old","anthropic_content_blocks":[{"type":"thinking","signature":"ok"},{"type":"text","text":"old"}],"bedrock_content_blocks":[{"text":"old"}]});
    rewrite_user_content(&mut m, json!([{"type":"text","text":"猫"},"dog"]));
    assert_eq!(m["anthropic_content_blocks"][0]["signature"], "ok");
    assert_eq!(m["anthropic_content_blocks"][1]["text"], "猫\ndog");
    assert_eq!(m["bedrock_content_blocks"][0]["text"], "猫\ndog");
    rewrite_user_content(&mut m, json!([{"type":"image"}]));
    assert!(
        m.get("anthropic_content_blocks").is_none() && m.get("bedrock_content_blocks").is_none()
    );
}
