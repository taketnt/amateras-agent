#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_inspection.rs"]
pub mod support;
use fixture::{json, root, Value};
use support::*;

fn sample() -> Panel {
    let v = setup();
    v.add(json!({"role":"user","content":"質問 PRIVATE","timestamp":10}));
    v.add(json!({"role":"assistant","content":"回答","timestamp":12.5}));
    v
}
fn snapshot(v: &mut Panel) -> Value {
    let out = v.result(EXPORT, json!({}));
    serde_json::from_str(out["content"].as_str().unwrap()).unwrap()
}
#[test]
fn defaults() {
    let mut v = sample();
    let out = v.result(EXPORT, json!({}));
    assert_eq!(out["format"], "json");
    assert!(out["filename"].as_str().unwrap().ends_with(".json"));
    let s = snapshot(&mut v);
    assert_eq!(s["id"], root());
    assert_eq!(s["title"], "親");
    assert_eq!(s["message_count"], 2);
    assert_eq!(s["messages"][0]["content"], "質問 PRIVATE");
    assert_eq!(s["messages"][1]["role"], "assistant");
}
#[test]
fn times() {
    let mut v = sample();
    let r = snapshot(&mut v);
    assert_eq!(r["timings"]["wall_clock_ms"], 2500);
    assert_eq!(r["timings"]["role_counts"]["user"], 1);
    assert_eq!(r["timings"]["role_counts"]["assistant"], 1);
}
#[test]
fn empty() {
    let mut v = setup();
    let r = snapshot(&mut v);
    assert_eq!(r["messages"], json!([]));
    assert_eq!(r["message_count"], 0);
    assert_eq!(r["timings"]["available"], false);
}
#[test]
fn markdown() {
    let mut v = sample();
    let r = v.result(EXPORT, json!({"format":"markdown"}));
    assert_eq!(r["format"], "md");
    let text = r["content"].as_str().unwrap();
    for fragment in ["親", "質問 PRIVATE", "回答", "User", "Assistant"] {
        assert!(text.contains(fragment), "{text}");
    }
    assert!(r["filename"].as_str().unwrap().ends_with(".md"));
}
#[test]
fn html() {
    let mut v = sample();
    v.add(json!({"role":"user","content":"<script>alert(1)</script>"}));
    let r = v.result(EXPORT, json!({"format":"html"}));
    let text = r["content"].as_str().unwrap();
    assert!(text.contains("&lt;script&gt;"));
    assert!(!text.contains("<script>alert"));
    assert!(text.contains("回答"));
    assert!(r["filename"].as_str().unwrap().ends_with(".html"));
}
#[test]
fn aliases() {
    let mut v = sample();
    for (fmt, want) in [
        ("snapshot", "json"),
        ("", "json"),
        (" MD ", "md"),
        ("Markdown", "md"),
        ("HTML", "html"),
    ] {
        assert_eq!(v.result(EXPORT, json!({"format":fmt}))["format"], want);
    }
}
#[test]
fn bad_format() {
    for format in [
        json!("pdf"),
        json!("../text"),
        json!(" "),
        json!(null),
        json!(true),
    ] {
        let mut v = setup();
        assert_eq!(
            v.send(EXPORT, json!({"format":format}))["error"]["code"],
            4001
        );
        assert_eq!(v.owner.checks.get(), 0);
    }
}
#[test]
fn no_file_parameter() {
    let mut v = setup();
    assert_eq!(
        v.send(EXPORT, json!({"path":"elsewhere"}))["error"]["code"],
        4001
    );
    assert_eq!(v.owner.checks.get(), 0);
}
#[test]
fn bad_redact() {
    let mut v = setup();
    assert_eq!(
        v.send(EXPORT, json!({"redact":"true"}))["error"]["code"],
        4001
    );
}
#[test]
fn explicit_deny() {
    let mut v = sample();
    v.owner.allow = false;
    for redact in [false, true] {
        let r = v.send(EXPORT, json!({"redact":redact}));
        assert_eq!(r["error"]["code"], 4001);
        assert!(!r.to_string().contains("PRIVATE"));
    }
}
#[test]
fn masking_required() {
    let mut v = sample();
    v.owner.mask_only = true;
    assert!(v.send(EXPORT, json!({})).get("error").is_some());
    assert!(!v
        .result(EXPORT, json!({"redact":true}))
        .to_string()
        .contains("PRIVATE"));
}
#[test]
fn redact_all_formats() {
    let mut v = sample();
    v.db.execute(
        "UPDATE sessions SET title='PRIVATE title',model='PRIVATE model'",
        [],
    )
    .unwrap();
    for fmt in ["json", "md", "html"] {
        let r = v.result(EXPORT, json!({"format":fmt,"redact":true}));
        assert!(!r.to_string().contains("PRIVATE"));
        assert!(r["content"].as_str().unwrap().contains("masked"));
    }
}
#[test]
fn masking_failure() {
    let mut v = sample();
    v.owner.mask_error = true;
    let r = v.send(EXPORT, json!({"redact":true}));
    assert_eq!(r["error"]["message"], "redaction_failed");
    assert!(!r.to_string().contains("PRIVATE"));
    assert!(r.get("result").is_none());
}
#[test]
fn mask_does_not_mutate() {
    let mut v = sample();
    let before = v.db.total_changes();
    v.result(EXPORT, json!({"redact":true}));
    assert!(snapshot(&mut v).to_string().contains("PRIVATE"));
    assert_eq!(before, v.db.total_changes());
}
#[test]
fn read_only() {
    let mut v = sample();
    v.db.execute_batch("PRAGMA query_only=ON").unwrap();
    let before = fs::read_dir(&v.app.dir).unwrap().count();
    for format in ["json", "md", "html"] {
        v.result(EXPORT, json!({"format":format}));
    }
    assert_eq!(before, fs::read_dir(&v.app.dir).unwrap().count());
}
#[test]
fn no_private_state() {
    let mut v = sample();
    v.db.execute("UPDATE sessions SET system_prompt='SECRET',model_config='SECRET',user_id='SECRET',tool_names='SECRET'",[]).unwrap();
    v.add(json!({"role":"assistant","content":"ok","reasoning":"SECRET","provider":"SECRET","api_content":"SECRET","tool_calls":[{"id":"id","function":{"name":"lookup","arguments":"SECRET"}}]}));
    let r = snapshot(&mut v);
    assert!(!r.to_string().contains("SECRET"));
    assert_eq!(
        r["messages"][2]["tool_calls"][0]["function"]["name"],
        "lookup"
    );
}
#[test]
fn hidden_rows() {
    let mut v = sample();
    for mut row in [
        json!({"active":false}),
        json!({"display_kind":"hidden"}),
        json!({"display_metadata":{"model_only":true}}),
        json!({"display_metadata":{"compaction_inflight_task_restatement":true}}),
    ] {
        row["role"] = json!("user");
        row["content"] = json!("SECRET");
        v.add(row);
    }
    v.add(json!({"role":"system","content":"SECRET"}));
    let r = snapshot(&mut v);
    assert_eq!(r["message_count"], 2);
    assert!(!r.to_string().contains("SECRET"));
}
#[test]
fn compacted() {
    let mut v = setup();
    v.add(json!({"role":"user","content":"old","active":false,"compacted":true}));
    assert_eq!(snapshot(&mut v)["messages"][0]["content"], "old");
}
#[test]
fn summary() {
    let mut v = sample();
    v.add(json!({"role":"user","_compressed_summary":true,"content":"[CONTEXT SUMMARY]: SECRET"}));
    assert!(!snapshot(&mut v).to_string().contains("SECRET"));
}
#[test]
fn no_remote_images() {
    let mut v = setup();
    v.add(json!({"role":"user","content":[{"type":"text","text":"visible"},{"type":"image_url","image_url":{"url":"https://example.invalid/SECRET"}}]}));
    for fmt in ["json", "md", "html"] {
        let r = v.result(EXPORT, json!({"format":fmt}));
        assert!(r.to_string().contains("visible"));
        assert!(!r.to_string().contains("SECRET"));
    }
}
#[test]
fn tool_fence() {
    let mut v = sample();
    v.add(json!({"role":"tool","name":"<lookup>","content":"result\n```\nmore"}));
    let r = v.result(EXPORT, json!({"format":"md"}));
    let s = r["content"].as_str().unwrap();
    assert!(s.contains("&lt;lookup&gt;"));
    assert!(s.contains("more"));
}
#[test]
fn lineage() {
    let mut v = sample();
    v.rotate();
    v.add(json!({"role":"user","content":"later"}));
    let s = snapshot(&mut v);
    assert_eq!(s["id"], "next");
    assert_eq!(s["message_count"], 3);
    assert_eq!(s["messages"][2]["content"], "later");
}
#[test]
fn blocked_ancestor() {
    let mut v = sample();
    v.rotate();
    v.owner.blocked = root();
    let r = v.send(EXPORT, json!({}));
    assert_eq!(r["error"]["code"], 4001);
    assert!(!r.to_string().contains("PRIVATE"));
}
#[test]
fn branch_isolated() {
    let mut v = sample();
    v.rotate();
    v.db.execute(
        "UPDATE sessions SET model_config=? WHERE id='next'",
        [json!({"_branched_from":root()}).to_string()],
    )
    .unwrap();
    v.add(json!({"role":"user","content":"branch"}));
    let r = snapshot(&mut v);
    assert_eq!(r["message_count"], 1);
    assert!(!r.to_string().contains("PRIVATE"));
}
#[test]
fn safe_name() {
    let mut v = setup();
    let id = "../PRIVATE/異常";
    v.db.execute("UPDATE sessions SET id=?", [id]).unwrap();
    v.owner.b.target = id.into();
    let r = v.result(EXPORT, json!({"redact":true}));
    let name = r["filename"].as_str().unwrap();
    assert!(!name.contains('/'));
    assert!(!name.contains(".."));
    assert!(!name.contains("PRIVATE"));
    assert!(name.ends_with(".json"));
}
#[test]
fn row_guard() {
    let mut v = setup();
    v.db.execute("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<16384) INSERT INTO messages SELECT ?,i,'{}' FROM n",[root()]).unwrap();
    assert_eq!(
        v.send(EXPORT, json!({}))["error"]["message"],
        "export_too_large"
    );
}
#[test]
fn content_limit() {
    let mut v = setup();
    v.add(json!({"role":"user","content":"x".repeat(4*1024*1024)}));
    let r = v.send(EXPORT, json!({}));
    assert_eq!(r["error"]["message"], "export_too_large");
    assert!(r.get("result").is_none());
}
#[test]
fn bad_row() {
    let mut v = setup();
    v.db.execute("INSERT INTO messages VALUES(?,0,'PRIVATE')", [root()])
        .unwrap();
    let r = v.send(EXPORT, json!({}));
    assert_eq!(r["error"]["message"], "storage_unavailable");
    assert!(!r.to_string().contains("PRIVATE"));
}
#[test]
fn transaction() {
    let mut v = sample();
    v.db.execute_batch("BEGIN").unwrap();
    v.add(json!({"role":"user","content":"uncommitted"}));
    assert_eq!(snapshot(&mut v)["message_count"], 3);
    assert!(!v.db.is_autocommit());
    v.db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(snapshot(&mut v)["message_count"], 2);
}
