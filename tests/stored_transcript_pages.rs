#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/stored_transcript.rs"]
pub mod support;
use fixture::{append, json, Value};
use support::*;

fn sample() -> View {
    let v = view();
    for t in ["one", "two", "three", "four", "five"] {
        v.add(t);
    }
    v
}
fn next(v: &mut View, r: &Value, order: &str) -> Value {
    v.page(json!({"limit":2,"order":order,"cursor":r["next_cursor"]}))
}
#[test]
fn initial() {
    let mut v = sample();
    let r = v.page(json!({}));
    assert_eq!(texts(&r), ["one", "two", "three", "four", "five"]);
    assert_eq!(r["reset"], true);
    assert!(r["next_cursor"].is_string());
}
#[test]
fn ascending() {
    let mut v = sample();
    let r = v.page(json!({"limit":2}));
    assert_eq!(texts(&r), ["one", "two"]);
    let r = next(&mut v, &r, "oldest");
    assert_eq!(texts(&r), ["three", "four"]);
    assert_eq!(r["reset"], false);
    let r = next(&mut v, &r, "oldest");
    assert_eq!(texts(&r), ["five"]);
    assert!(next(&mut v, &r, "oldest")["rows"]
        .as_array()
        .unwrap()
        .is_empty());
}
#[test]
fn descending() {
    let mut v = sample();
    let r = v.page(json!({"limit":2,"order":"latest"}));
    assert_eq!(texts(&r), ["four", "five"]);
    let r = next(&mut v, &r, "latest");
    assert_eq!(texts(&r), ["two", "three"]);
    assert_eq!(r["reset"], false);
    let r = next(&mut v, &r, "latest");
    assert_eq!(texts(&r), ["one"]);
    assert!(r["next_cursor"].is_null());
}
#[test]
fn change_limit() {
    let mut v = sample();
    let r = v.page(json!({"limit":1}));
    let r = next(&mut v, &r, "oldest");
    assert_eq!(texts(&r), ["two", "three"]);
}
#[test]
fn reject_new_order() {
    let mut v = sample();
    let r = v.page(json!({"limit":1}));
    assert!(v
        .send(json!({"order":"latest","cursor":r["next_cursor"]}))
        .get("error")
        .is_some());
}
#[test]
fn reject_new_session() {
    let mut v = sample();
    let r = v.page(json!({"limit":1}));
    v.policy.binding.logical = "second".into();
    assert!(v
        .send(json!({"session_id":"second","cursor":r["next_cursor"]}))
        .get("error")
        .is_some());
}
#[test]
fn poll_after_append() {
    let mut v = sample();
    let r = v.page(json!({}));
    v.add("fresh");
    let new = next(&mut v, &r, "oldest");
    assert_eq!(texts(&new), ["fresh"]);
    assert_eq!(new["reset"], false);
}
#[test]
fn idle_poll() {
    let mut v = view();
    let r = v.page(json!({}));
    let second = next(&mut v, &r, "oldest");
    assert_eq!(second["reset"], false);
    assert_eq!(r["next_cursor"], second["next_cursor"]);
    v.add("first");
    assert_eq!(texts(&next(&mut v, &second, "oldest")), ["first"]);
}
#[test]
fn empty_reverse() {
    let mut v = view();
    let r = v.page(json!({"order":"latest"}));
    assert!(r["next_cursor"].is_null());
    assert_eq!(r["rows"], json!([]));
}
#[test]
fn changed_revision() {
    let mut v = sample();
    let r = v.page(json!({}));
    v.db.execute(
        "UPDATE sessions SET revision=revision+1 WHERE id='root'",
        [],
    )
    .unwrap();
    let r = next(&mut v, &r, "oldest");
    assert_eq!(r["reset"], true);
    assert_eq!(texts(&r), ["one", "two"]);
}
#[test]
fn deletion_resets() {
    let mut v = sample();
    let r = v.page(json!({}));
    v.db.execute("DELETE FROM messages WHERE session_id='root' AND seq=0", [])
        .unwrap();
    assert_eq!(next(&mut v, &r, "oldest")["reset"], true);
}
#[test]
fn rotation_resets() {
    let mut v = sample();
    let r = v.page(json!({}));
    v.compress();
    v.add("after");
    let new = next(&mut v, &r, "oldest");
    assert_eq!(new["reset"], true);
    assert_eq!(texts(&new), ["one", "two"]);
}
#[test]
fn reverse_rotation_resets() {
    let mut v = sample();
    let r = v.page(json!({"order":"latest","limit":1}));
    v.compress();
    v.add("six");
    let new = next(&mut v, &r, "latest");
    assert_eq!(new["reset"], true);
    assert_eq!(texts(&new), ["five", "six"]);
}
#[test]
fn limit_and_tool_results() {
    let mut v = view();
    v.add("call");
    for _ in 0..70 {
        append(&v.db, "root", json!({"role":"tool","content":"result"}));
    }
    let r = v.page(json!({"limit":1}));
    assert_eq!(texts(&r).len(), 65);
    assert_eq!(texts(&next(&mut v, &r, "oldest")).len(), 6);
}
#[test]
fn reverse_tool_results() {
    let mut v = view();
    append(&v.db, "root", json!({"role":"assistant","content":"call"}));
    for _ in 0..3 {
        append(&v.db, "root", json!({"role":"tool","content":"result"}));
    }
    let r = v.page(json!({"limit":1,"order":"latest"}));
    assert_eq!(texts(&r), ["call", "result", "result", "result"]);
    assert!(r["next_cursor"].is_null());
}
#[test]
fn maximum_page() {
    let mut v = view();
    for _ in 0..501 {
        v.add("m");
    }
    let r = v.page(json!({"limit":500}));
    assert_eq!(texts(&r).len(), 500);
    assert_eq!(texts(&next(&mut v, &r, "oldest")), ["m"]);
}
#[test]
fn oversized_unicode() {
    let mut v = view();
    v.add(&"雪".repeat(800000));
    v.add("after");
    let r = v.page(json!({"limit":1}));
    assert_eq!(r["rows"][0]["truncated"], true);
    assert!(r["rows"].to_string().len() <= PAGE_BYTES);
    assert!(texts(&r)[0].ends_with('雪'));
    assert_eq!(texts(&next(&mut v, &r, "oldest")), ["after"]);
}
#[test]
fn page_budget() {
    let mut v = view();
    v.add(&"a".repeat(1100000));
    v.add(&"b".repeat(1100000));
    let r = v.page(json!({}));
    assert_eq!(texts(&r).len(), 1);
    let n = next(&mut v, &r, "oldest");
    assert_eq!(texts(&n)[0].len(), 1100000);
}
#[test]
fn replay_cursor() {
    let mut v = sample();
    let r = v.page(json!({"limit":1}));
    assert_eq!(next(&mut v, &r, "oldest"), next(&mut v, &r, "oldest"));
}
#[test]
fn storage_count() {
    let mut v = view();
    v.add("shown");
    for extra in [
        json!({"active":false}),
        json!({"display_kind":"hidden"}),
        json!({"display_metadata":{"model_only":true}}),
        json!({"display_metadata":{"compaction_inflight_task_restatement":true}}),
    ] {
        let mut row = extra;
        row["role"] = json!("user");
        row["content"] = json!("SECRET");
        append(&v.db, "root", row);
    }
    assert_eq!(v.count(), 1);
    assert_eq!(texts(&v.page(json!({}))), ["shown"]);
    let r = roster::fields(&v.db, Some("owner")).unwrap();
    assert_eq!(r["last_session"]["live_message_count"], 1);
    assert_eq!(r["last_session"]["preview"], "shown");
}
#[test]
fn count_empty() {
    let v = view();
    assert_eq!(v.count(), 0);
}
#[test]
fn count_compacted() {
    let v = view();
    append(
        &v.db,
        "root",
        json!({"role":"user","content":"old","active":false,"compacted":true}),
    );
    assert_eq!(v.count(), 1);
}
#[test]
fn count_optional_on_error() {
    let v = view();
    v.db.execute("INSERT INTO messages VALUES('root',0,'bad')", [])
        .unwrap();
    assert!(display_message_count(&v.db, "root").is_err());
    assert!(
        roster::fields(&v.db, Some("owner")).unwrap()["last_session"]
            .get("live_message_count")
            .is_none()
    );
}
#[test]
fn handoff() {
    let mut v = view();
    append(
        &v.db,
        "root",
        json!({"role":"user","content":"[CONTEXT SUMMARY]: saved","_compressed_summary":true,"timestamp":10}),
    );
    v.add("later");
    let r = v.page(json!({}));
    assert_eq!(texts(&r), ["saved", "later"]);
    assert_eq!(r["rows"][0]["row_kind"], "compaction");
    assert_eq!(r["rows"][0]["role"], "system");
    assert_eq!(r["rows"][1]["row_kind"], "message");
}
fn carrier() -> View {
    let v = view();
    append(
        &v.db,
        "root",
        json!({"role":"user","_compressed_summary":true,"content":"[CONTEXT SUMMARY]: past\n--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---\nnow"}),
    );
    v
}
#[test]
fn split_handoff() {
    let mut v = carrier();
    let r = v.page(json!({"limit":1}));
    assert_eq!(texts(&r), ["past"]);
    assert_eq!(texts(&next(&mut v, &r, "oldest")), ["now"]);
}
#[test]
fn split_handoff_reverse() {
    let mut v = carrier();
    let r = v.page(json!({"limit":1,"order":"latest"}));
    assert_eq!(texts(&r), ["now"]);
    let prev = next(&mut v, &r, "latest");
    assert_eq!(texts(&prev), ["past"]);
    assert!(prev["next_cursor"].is_null());
}
#[test]
fn stable_row_ids() {
    let mut v = sample();
    let r = v.page(json!({}));
    let r2 = v.page(json!({"order":"latest"}));
    assert_eq!(r["rows"], r2["rows"]);
    assert!(r["rows"][0]["row_id"].is_i64());
}
#[test]
fn roles() {
    for role in ["user", "assistant", "system", "tool"] {
        let row = display_row(json!({"role":role,"content":"text"}), false).unwrap();
        assert_eq!(row["role"], role);
    }
    assert!(display_row(json!({"role":"private"}), false).is_none());
}
#[test]
fn segments_budget() {
    let mut v = view();
    v.db.execute_batch(
        "WITH RECURSIVE n(x) AS (SELECT 0 UNION ALL SELECT x+1 FROM n WHERE x<16384)
INSERT INTO messages SELECT 'root',x,'{}' FROM n",
    )
    .unwrap();
    assert!(display_message_count(&v.db, "root").is_err());
    assert_eq!(
        v.send(json!({}))["error"]["message"],
        "transcript_too_large"
    );
    v.compress();
    v.add("fresh");
    assert_eq!(texts(&v.page(json!({}))), ["fresh"]);
}

#[test]
fn preview_compaction() {
    let v = carrier();
    let r = roster::fields(&v.db, Some("owner")).unwrap();
    assert_eq!(r["last_session"]["preview"], "now");
}
#[test]
fn preview_summary_only() {
    let v = view();
    v.add("shown");
    append(
        &v.db,
        "root",
        json!({"role":"assistant","_compressed_summary":true,"content":"[CONTEXT SUMMARY]: SECRET"}),
    );
    let r = roster::fields(&v.db, Some("owner")).unwrap();
    assert_eq!(r["last_session"]["preview"], "shown");
}
#[test]
fn preview_numeric_flags() {
    let v = view();
    v.add("shown");
    for key in ["model_only", "compaction_inflight_task_restatement"] {
        append(
            &v.db,
            "root",
            json!({"role":"assistant","display_metadata":{(key):1},"content":"SECRET"}),
        );
    }
    let r = roster::fields(&v.db, Some("owner")).unwrap();
    assert_eq!(r["last_session"]["preview"], "shown");
}
#[test]
fn preview_canonical() {
    let v = view();
    v.add("shown");
    v.db.execute(
        "UPDATE sessions SET title='Bot Chat',hidden=1 WHERE id='root'",
        [],
    )
    .unwrap();
    append(
        &v.db,
        "root",
        json!({"role":"user","display_kind":"hidden","content":"SECRET"}),
    );
    let r = roster::fields(&v.db, Some("owner")).unwrap();
    assert_eq!(r["canonical_session"]["preview"], "shown");
}
