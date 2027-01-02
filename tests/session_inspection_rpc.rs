#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_inspection.rs"]
pub mod support;
use fixture::{json, root};
use support::*;

use client::{actor, link, rpc, Handler};
#[test]
fn unmounted() {
    let mut v = setup();
    for m in [STATS, EXPORT, TREES, ACCOUNT] {
        let r = rpc(
            &mut link(),
            &mut v.app.host,
            m,
            json!({"session_id":root()}),
        );
        assert_eq!(r["error"]["code"], -32601);
    }
}
#[test]
fn subscription_required() {
    let mut v = setup();
    for m in [STATS, EXPORT, ACCOUNT] {
        let r = rpc(&mut link(), &mut v.mount(), m, json!({"session_id":root()}));
        assert_eq!(r["error"]["code"], 4001);
    }
    assert_eq!(v.owner.checks.get(), 0);
}
#[test]
fn worktrees_unattached() {
    let mut v = setup();
    assert_eq!(v.rows(), json!([]));
    assert_eq!(v.owner.checks.get(), 2);
}
#[test]
fn read_required() {
    let mut v = setup();
    for m in [STATS, EXPORT, ACCOUNT, TREES] {
        assert!(v
            .mount()
            .inspect_session(&actor(&["control"]), m, &json!({"session_id":root()}))
            .is_err());
    }
    assert_eq!(v.owner.checks.get(), 0);
}
#[test]
fn revoked_owner() {
    let mut v = setup();
    v.app.host.revoked = true;
    assert!(v
        .mount()
        .inspect_session(&actor(&["read"]), STATS, &json!({"session_id":root()}))
        .is_err());
    assert_eq!(v.owner.checks.get(), 0);
}
#[test]
fn generation_change() {
    for m in [STATS, EXPORT, ACCOUNT, TREES] {
        let mut v = setup();
        v.owner.revoke = true;
        let r = v.send(m, json!({}));
        assert_eq!(r["error"]["code"], 4001, "{r}");
        assert!(r.get("result").is_none());
    }
}
#[test]
fn wrong_scope() {
    for i in 0..6 {
        let mut v = setup();
        match i {
            0 => v.owner.b.profile = "other".into(),
            1 => v.owner.b.subject = "other".into(),
            2 => v.owner.b.logical = "other".into(),
            3 => v.owner.b.target = "".into(),
            4 => v.owner.blocked = root(),
            _ => v.owner.deny = true,
        }
        assert_eq!(v.send(STATS, json!({}))["error"]["code"], 4001);
    }
}
#[test]
fn invalid_options() {
    for m in [STATS, EXPORT, TREES, ACCOUNT] {
        let mut v = setup();
        assert_eq!(v.send(m, json!({"extra":true}))["error"]["code"], 4001);
        assert_eq!(v.owner.checks.get(), 0);
    }
}
#[test]
fn no_generic_access() {
    let mut v = setup();
    assert!(v
        .mount()
        .inspect_session(
            &actor(&["read"]),
            "session.mutate",
            &json!({"session_id":root()})
        )
        .is_err());
}
#[test]
fn mismatched_profile() {
    let mut v = setup();
    assert_eq!(
        v.send(TREES, json!({"profile":"else"}))["error"]["code"],
        4001
    );
    assert_eq!(v.owner.checks.get(), 0);
}
#[test]
fn idle() {
    let mut v = setup();
    let s = v.result(STATS, json!({}));
    assert_eq!(s["api_calls"], 0);
    assert_eq!(s["context_tokens"], 0);
    assert_eq!(s["total_tokens"], 0);
    assert!(s["rate_limit"].is_null());
}
#[test]
fn stored() {
    let mut v = setup();
    v.db.execute("UPDATE sessions SET model='local',api_call_count=3,input_tokens=11,output_tokens=7,cache_read_tokens=12,cache_write_tokens=4,reasoning_tokens=5",[]).unwrap();
    let s = v.result(STATS, json!({}));
    assert_eq!(s["model"], "local");
    assert_eq!(s["prompt_tokens"], 27);
    assert_eq!(s["completion_tokens"], 7);
    assert_eq!(s["total_tokens"], 18);
    assert_eq!(s["reasoning_tokens"], 5);
    assert_eq!(s["api_calls"], 3);
}
#[test]
fn live() {
    let mut v = setup();
    v.owner.usage.agent = Some(
        json!({"model":"demo","provider":"openrouter","session_input_tokens":20,"session_output_tokens":18,"_viewer_turn_output_base":10,"_fallback_activated":true,"private":"SECRET"}),
    );
    let s = v.result(STATS, json!({}));
    assert_eq!(s["input_tokens"], 20);
    assert_eq!(s["last_turn_tokens"], 8);
    assert_eq!(s["fallback_model"], "demo");
    assert_eq!(s["provider"], "openrouter");
    assert!(!s.to_string().contains("SECRET"));
}
#[test]
fn compressor() {
    let mut v = setup();
    v.owner.usage = UsageReading {
        agent: Some(
            json!({"context_compressor":{"context_length":128,"display_prompt_tokens":37,"compression_count":1}}),
        ),
        anchored_tokens: Some(200),
        active_subagents: 3,
        carried_compressions: 4,
        warm_until: None,
    };
    let s = v.result(STATS, json!({}));
    assert_eq!(s["context_tokens"], 128);
    assert_eq!(s["last_prompt_tokens"], 37);
    assert_eq!(s["compression_count"], 4);
    assert_eq!(s["active_subagents"], 3);
}
#[test]
fn latency() {
    let mut v = setup();
    v.owner.usage.agent =
        Some(json!({"_api_latency_history":[5,1,3],"_api_output_history":[20,40]}));
    let s = v.result(STATS, json!({}));
    assert_eq!(s["avg_latency_s"], 2.0);
    assert_eq!(s["tokens_per_s"], 15.0);
}
#[test]
fn rate_limits() {
    let mut v = setup();
    v.owner.usage.agent = Some(
        json!({"rate_limit":{"remaining":3,"reset":"SECRET","headers":{"Authorization":"SECRET"}}}),
    );
    let s = v.result(STATS, json!({}));
    assert_eq!(s["rate_limit"], json!({"remaining":3}));
}
#[test]
fn invalid_counters() {
    let mut v = setup();
    v.owner.usage.agent = Some(json!({"session_input_tokens":-1,"session_total_tokens":-5}));
    let s = v.result(STATS, json!({}));
    assert_eq!(s["total_tokens"], 0);
    assert_eq!(s["input_tokens"], 0);
}
#[test]
fn warm_cache() {
    let mut v = setup();
    v.owner.usage.warm_until = Some(123.);
    assert_eq!(v.result(STATS, json!({}))["prompt_cache_warm_until"], 123.);
    v.owner.usage.warm_until = Some(f64::NAN);
    assert!(v
        .result(STATS, json!({}))
        .get("prompt_cache_warm_until")
        .is_none());
}
#[test]
fn account() {
    let mut v = setup();
    v.owner.lines = vec!["残り 40%".into(), "next".into()];
    assert_eq!(
        v.result(ACCOUNT, json!({})),
        json!({"lines":["残り 40%","next"]})
    );
}
#[test]
fn no_account() {
    let mut v = setup();
    assert_eq!(v.result(ACCOUNT, json!({})), json!({"lines":[]}));
}
#[test]
fn account_bounds() {
    for lines in [
        vec!["a".repeat(4097)],
        vec!["a".into(); 129],
        vec!["\x1b[31mSECRET".into()],
        vec!["a\nb".into()],
    ] {
        let mut v = setup();
        v.owner.lines = lines;
        let r = v.send(ACCOUNT, json!({}));
        assert_eq!(r["error"]["code"], 4001);
        assert!(!r.to_string().contains("SECRET"));
    }
}
#[test]
fn branch() {
    let mut v = setup();
    let dir = v.checkout("repo");
    v.config(json!([{"path":dir}]));
    assert_eq!(
        v.rows(),
        json!([{"path":dir,"repo":dir,"branch":"main","subagent_id":null,"goal":null}])
    );
    fs::write(dir.join(".git/HEAD"), "ref: refs/heads/next/topic\n").unwrap();
    assert_eq!(v.rows()[0]["branch"], "next/topic");
}
#[test]
fn detached() {
    let mut v = setup();
    let dir = v.checkout("repo");
    fs::write(dir.join(".git/HEAD"), "a".repeat(40)).unwrap();
    v.config(json!([{"path":dir}]));
    let rows = v.rows();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(rows[0]["branch"].is_null());
}
#[test]
fn dedup() {
    let mut v = setup();
    let dir = v.checkout("repo");
    v.config(
        json!([{"path":dir},{"path":dir},{"path":dir,"subagent_id":"a","goal":"春".repeat(200)}]),
    );
    let rows = v.rows();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[1]["goal"], "春".repeat(160));
}
#[test]
fn linked_checkout() {
    let mut v = setup();
    let main = v.checkout("main");
    let lane = v.app.dir.join("lane");
    fs::create_dir(&lane).unwrap();
    let meta = main.join(".git/worktrees/lane");
    fs::create_dir_all(&meta).unwrap();
    fs::write(lane.join(".git"), "gitdir: ../main/.git/worktrees/lane").unwrap();
    fs::write(meta.join("HEAD"), "ref: refs/heads/topic").unwrap();
    fs::write(meta.join("commondir"), "../..").unwrap();
    v.config(json!([{"path":lane}]));
    let r = v.rows();
    assert_eq!(r[0]["repo"], main.to_str().unwrap());
    assert_eq!(r[0]["branch"], "topic");
    v.owner.roots = vec![lane];
    assert_eq!(v.rows(), json!([]));
}
#[test]
fn deleted_checkout() {
    let mut v = setup();
    let dir = v.checkout("repo");
    v.config(json!([{"path":dir}]));
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(v.rows(), json!([]));
}
#[test]
fn out_of_scope() {
    let mut v = setup();
    let dir = v.checkout("repo");
    v.config(json!([{"path":dir},{"path":"relative"},{"path":null}]));
    v.owner.roots.clear();
    assert_eq!(v.rows(), json!([]));
}
#[test]
fn compression_tip() {
    let mut v = setup();
    let dir = v.checkout("repo");
    v.rotate();
    v.config(json!([{"path":dir}]));
    v.owner.b.target = root();
    assert_eq!(v.rows()[0]["branch"], "main");
    v.owner.blocked = "next".into();
    assert_eq!(v.send(TREES, json!({}))["error"]["code"], 4001);
}
#[cfg(unix)]
#[test]
fn symlink_head() {
    let mut v = setup();
    let dir = v.checkout("repo");
    let head = dir.join(".git/HEAD");
    fs::rename(&head, dir.join("private")).unwrap();
    std::os::unix::fs::symlink(dir.join("private"), head).unwrap();
    v.config(json!([{"path":dir}]));
    assert_eq!(v.rows(), json!([]));
}
