#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/stored_transcript.rs"]
pub mod support;
use fixture::{append, json, Value};
use support::*;

use client::{actor, link, rpc, Handler};
fn denied(v: &mut View, p: Value) {
    let r = v.send(p);
    assert_eq!(r["error"]["code"], 4001, "{r}");
    assert!(r.get("result").is_none());
    assert!(!r.to_string().contains("SECRET"));
}
#[test]
fn unmounted() {
    let mut v = view();
    let r = rpc(
        &mut link(),
        &mut v.host,
        METHOD,
        json!({"session_id":"chat"}),
    );
    assert_eq!(r["error"]["code"], -32601);
}
#[test]
fn unattached() {
    let mut v = view();
    v.add("note");
    let a = actor(&["read"]);
    let p = json!({"session_id":"chat"});
    assert!(a.session(&p, "session:read").is_err());
    let before = v.db.total_changes();
    let r = v.mount().stored_transcript(&a, &p).unwrap();
    assert_eq!(texts(&r), ["note"]);
    assert_eq!(r["session_id"], "chat");
    assert!(a.session(&p, "session:read").is_err());
    assert_eq!(v.db.total_changes(), before);
}
#[test]
fn read_only_db() {
    let mut v = view();
    v.add("ok");
    v.db.execute_batch("PRAGMA query_only=ON").unwrap();
    assert_eq!(texts(&v.page(json!({}))), ["ok"]);
}
#[test]
fn no_read() {
    let mut v = view();
    let r = v
        .mount()
        .stored_transcript(&actor(&["control"]), &json!({"session_id":"chat"}));
    assert!(r.is_err());
    assert_eq!(v.policy.checks.get(), 0);
}
#[test]
fn wrong_profile() {
    let mut v = view();
    denied(&mut v, json!({"profile":"other"}));
    assert_eq!(v.policy.checks.get(), 0);
}
#[test]
fn bad_bindings() {
    for n in 0..5 {
        let mut v = view();
        v.add("SECRET");
        match n {
            0 => v.policy.binding.profile = "other".into(),
            1 => v.policy.binding.logical = "else".into(),
            2 => v.policy.binding.subject = "other".into(),
            3 => v.policy.binding.target = "".into(),
            _ => v.policy.deny = true,
        }
        denied(&mut v, json!({}));
    }
}
#[test]
fn generation_changed() {
    let mut v = view();
    v.add("SECRET");
    v.policy.revoke = true;
    denied(&mut v, json!({}));
    assert_eq!(v.policy.checks.get(), 2);
}
#[test]
fn owner_rejected() {
    let mut v = view();
    v.add("SECRET");
    v.db.execute("UPDATE sessions SET user_id='other' WHERE id='root'", [])
        .unwrap();
    denied(&mut v, json!({}));
}
#[test]
fn malformed() {
    for p in [
        json!({"session_id":" "}),
        json!({"session_id":"x".repeat(257)}),
        json!({"subagent_id":""}),
        json!({"cursor":true}),
        json!({"inline_images":"yes"}),
        json!({"order":"up"}),
        json!({"limit":0}),
        json!({"limit":501}),
        json!({"limit":-1}),
        json!({"bogus":true}),
    ] {
        let mut v = view();
        denied(&mut v, p);
        assert_eq!(v.policy.checks.get(), 0);
    }
}
#[test]
fn invalid_cursor_before_resolution() {
    for s in ["", "!", "e30", "a", "*", "1.2.3", &"a".repeat(1025)] {
        let mut v = view();
        denied(&mut v, json!({"cursor":s}));
        assert_eq!(v.policy.checks.get(), 0);
    }
}
#[test]
fn previous_segment_required() {
    let mut v = view();
    v.add("SECRET");
    v.compress();
    v.add("new");
    v.policy.blocked = "root".into();
    denied(&mut v, json!({}));
}
#[test]
fn reads_across_compression() {
    let mut v = view();
    v.add("before");
    v.compress();
    v.add("after");
    let r = v.page(json!({}));
    assert_eq!(texts(&r), ["before", "after"]);
    assert_eq!(r["session_id"], "chat");
}
#[test]
fn branch_excluded() {
    let mut v = view();
    v.add("SECRET");
    v.compress();
    v.db.execute(
        "UPDATE sessions SET model_config=? WHERE id='next'",
        [json!({"_branched_from":"root"}).to_string()],
    )
    .unwrap();
    v.add("branch");
    assert_eq!(texts(&v.page(json!({}))), ["branch"]);
}
#[test]
fn delegated_child() {
    let mut v = view();
    v.add("parent");
    v.child();
    v.policy.binding.running = true;
    let r = v.page(json!({"subagent_id":"helper"}));
    assert_eq!(texts(&r), ["child answer"]);
    assert_eq!(r["child_session_id"], "child");
    assert_eq!(r["running"], true);
    assert_eq!(r["available"], true);
    assert_eq!(r["session_id"], "chat");
}
#[test]
fn child_without_receipt() {
    let mut v = view();
    v.insert(
        "child",
        "subagent",
        Some("root"),
        json!({"_subagent_id":"helper"}),
    );
    let r = v.page(json!({"subagent_id":"helper"}));
    assert_eq!(r["available"], false);
    assert!(r["child_session_id"].is_null());
}
#[test]
fn foreign_child() {
    let mut v = view();
    v.child();
    v.policy.blocked = "child".into();
    denied(&mut v, json!({"subagent_id":"helper"}));
}
#[test]
fn missing_child() {
    let mut v = view();
    v.add("SECRET");
    v.policy.binding.running = true;
    let r = v.page(json!({"subagent_id":"missing"}));
    assert_eq!(r["rows"], json!([]));
    assert_eq!(r["available"], false);
    assert_eq!(r["running"], true);
    assert_eq!(r["reset"], true);
    assert!(r["next_cursor"].is_null());
}
#[test]
fn unrelated_child() {
    let mut v = view();
    v.insert("else", "cli", None, json!({}));
    v.insert(
        "other",
        "subagent",
        Some("else"),
        json!({"_delegate_from":"else","_subagent_id":"helper"}),
    );
    assert_eq!(v.page(json!({"subagent_id":"helper"}))["available"], false);
}
#[test]
fn child_cursor_binding() {
    let mut v = view();
    v.child();
    let r = v.page(json!({"subagent_id":"helper"}));
    denied(&mut v, json!({"cursor":r["next_cursor"]}));
    denied(
        &mut v,
        json!({"subagent_id":"other","cursor":r["next_cursor"]}),
    );
}
#[test]
fn images_require_grant() {
    let mut v = view();
    denied(&mut v, json!({"inline_images":true}));
}
#[test]
fn private_fields() {
    let mut v = view();
    append(
        &v.db,
        "root",
        json!({"role":"assistant","content":"answer","reasoning":"SECRET","display_metadata":{"private":"SECRET"},"provider":"SECRET","tool_calls":[{"id":"a","function":{"name":"lookup","arguments":"SECRET"}}]}),
    );
    let r = v.page(json!({}));
    assert_eq!(r["rows"][0]["tool_calls"][0]["function"]["name"], "lookup");
    assert!(!r.to_string().contains("SECRET"));
}
#[test]
fn inline_image() {
    let mut v = view();
    v.policy.binding.inline_images = true;
    append(
        &v.db,
        "root",
        json!({"role":"user","content":[{"type":"text","text":"photo"},{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgo=","extra":"SECRET"}}]}),
    );
    let r = v.page(json!({}));
    assert_eq!(texts(&r), ["photo"]);
    assert!(!r.to_string().contains("base64"));
    let r = v.page(json!({"inline_images":true}));
    assert_eq!(r["rows"][0]["content"][1]["type"], "image_url");
    assert!(!r.to_string().contains("SECRET"));
}
#[test]
fn external_image() {
    for url in [
        "file:///SECRET",
        "https://domain.invalid/SECRET",
        "data:image/jpeg;base64,iVBORw0KGgo=",
        "data:text/html;base64,dGVzdA==",
    ] {
        let r = display_row(
            json!({"role":"user","content":[{"type":"image_url","image_url":{"url":url}}]}),
            true,
        )
        .unwrap();
        assert!(r.get("content").is_none());
    }
}
#[test]
fn corrupt_row() {
    let mut v = view();
    v.db.execute("INSERT INTO messages VALUES('root',0,'SECRET')", [])
        .unwrap();
    denied(&mut v, json!({}));
}
#[test]
fn transaction_preserved() {
    let mut v = view();
    v.db.execute_batch("BEGIN").unwrap();
    v.add("inside");
    assert_eq!(texts(&v.page(json!({}))), ["inside"]);
    assert!(!v.db.is_autocommit());
    v.db.execute_batch("ROLLBACK").unwrap();
    assert!(texts(&v.page(json!({}))).is_empty());
}
