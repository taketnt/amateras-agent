use amateras_agent::session_rules::turns::{
    ordered_tool_call_uids, pack_tool_call_uids, repair_message_sequence as repair,
};
use serde_json::{json, Value};

fn call(id: &str, name: &str) -> Value {
    json!({"id":id,"function":{"name":name,"arguments":"{}"}})
}
fn batch(calls: Vec<Value>) -> Value {
    json!({"role":"assistant","tool_calls":calls,"content":""})
}
fn result(id: &str) -> Value {
    json!({"role":"tool","tool_call_id":id,"content":id})
}
fn user(text: &str) -> Value {
    json!({"role":"user","content":text})
}

#[test]
fn replay_batch_orphan_and_alias() {
    let mut a = call("a", "write_file");
    a["response_item_id"] = json!("alias");
    let original = vec![
        result("a"),
        batch(vec![a, call("b", "read_file")]),
        result("b"),
        result("alias"),
        result("a"),
        user("next"),
        result("a"),
    ];
    let copy = original.clone();
    let fixed = repair(&original, true);
    assert_eq!(fixed.len(), 4);
    assert_eq!(fixed[1]["content"], "alias");
    assert_eq!(fixed[2]["content"], "b");
    assert_eq!(original, copy);
    assert_eq!(repair(&fixed, true), fixed);
}

#[test]
fn replay_batch_distinguishes_missing_effects() {
    let row = batch(vec![call("a", "read_file"), call("b", "write_file")]);
    assert!(repair(std::slice::from_ref(&row), false).is_empty());
    let fixed = repair(&[row], true);
    assert_eq!(fixed.len(), 2);
    assert_eq!(fixed[0]["tool_calls"].as_array().unwrap().len(), 1);
    assert_eq!(fixed[1]["effect_disposition"], "unknown");
    assert_eq!(fixed[1]["tool_call_id"], "b");
    assert_eq!(repair(&fixed, true), fixed);
}

#[test]
fn replay_batch_durable_partial_and_real_receipt() {
    let mut a = batch(vec![call("x", "write_file"), call("y", "read_file")]);
    let mut y = result("y");
    a["_db_persisted"] = json!(true);
    y["_db_persisted"] = json!(true);
    let mut fixed = repair(&[a, y], false);
    assert_eq!(fixed[1]["_projected_orphan"], true);
    fixed.push(result("x"));
    let done = repair(&fixed, true);
    assert_eq!(done.len(), 3);
    assert_eq!(done[1], result("x"));
}

#[test]
fn replay_batch_occurrences_keep_null_holes() {
    let calls = vec![call("r", "write_file"), call("r", "write_file")];
    let packed = pack_tool_call_uids(&calls, &[None, Some("second")]);
    assert_eq!(packed, json!({"r":[null,"second"]}));
    assert_eq!(
        ordered_tool_call_uids(&calls, &packed),
        [None, Some("second")]
    );
    let mut a = batch(calls);
    a["_tool_call_uids"] = packed;
    let mut b = result("r");
    b["_tool_call_uid"] = json!("second");
    let fixed = repair(&[a, b], true);
    assert_eq!(fixed.len(), 3);
    assert_eq!(fixed[1]["_projected_orphan"], true);
    assert_eq!(fixed[2]["_tool_call_uid"], "second");
}

#[test]
fn replay_batch_prune_invalidates_stamp_not_text() {
    let mut row = batch(vec![call("z", "read_file")]);
    row["content"] = json!("keep");
    row["_db_persisted"] = json!(true);
    let fixed = repair(&[row], true);
    assert_eq!(fixed, vec![json!({"role":"assistant","content":"keep"})]);
}

#[test]
fn replay_text_preserves_spans_and_sidecars() {
    let mut a = user("日本");
    a["message_uid"] = json!("a");
    a["api_content"] = json!("old");
    let mut b = user("語");
    b["message_uid"] = json!("b");
    let fixed = repair(&[a, b], true);
    assert_eq!(fixed[0]["content"], "日本\n\n語");
    assert_eq!(fixed[0]["_merged_turn_spans"], json!([["a", 2], ["b", 1]]));
    assert!(fixed[0].get("api_content").is_none());
    assert_eq!(repair(&fixed, true), fixed);
}

#[test]
fn replay_text_keeps_boundaries() {
    for (k, v) in [
        ("display_kind", json!("steer")),
        ("observed", json!(true)),
        ("_compressed_summary", json!(true)),
    ] {
        let mut a = user("context");
        a[k] = v;
        assert_eq!(repair(&[a, user("hi")], true).len(), 2);
    }
    let fixed = repair(
        &[
            user("\0json:[{\"type\":\"image\"}]"),
            user("hi"),
            user("\0json:invalid"),
        ],
        true,
    );
    assert_eq!(fixed.len(), 3);
    assert!(fixed[0]["content"].is_array());
}

#[test]
fn replay_text_interim_and_provisional() {
    let mut a =
        json!({"role":"assistant","content":"draft","finish_reason":"verification_required"});
    let b = json!({"role":"assistant","content":"done"});
    assert_eq!(repair(&[a.clone(), b.clone()], true), [b.clone()]);
    a["finish_reason"] = json!("incomplete");
    assert_eq!(repair(&[a, b], true).len(), 2);
}

#[test]
fn replay_text_merges_calls_and_reasoning() {
    let a = json!({"role":"assistant","content":" one ","api_content":"old","tool_calls":[]});
    let mut b = batch(vec![call("a", "read_file")]);
    b["reasoning_content"] = json!("think");
    b["content"] = json!("two");
    let fixed = repair(&[a, b, result("a")], true);
    assert_eq!(fixed.len(), 2);
    assert_eq!(fixed[0]["content"], "one\ntwo");
    assert_eq!(fixed[0]["reasoning_content"], "think");
    assert!(fixed[0].get("api_content").is_none());
}
