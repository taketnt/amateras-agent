#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/mcp_sign_in.rs"]
pub mod sign_in;
#[path = "transfer/gateway_mcp.rs"]
pub mod support;
use fixture::json;
use sign_in::*;

use std::time::{Duration, Instant};

#[test]
fn cancel_waiting_closes_once() {
    let (mut h, r) = opened("");
    for _ in 0..2 {
        assert_eq!(h.ok(CANCEL, session()), json!({"ok":true,"status":"error"}));
    }
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    let p = h.ok(POLL, session());
    assert_eq!(p["status"], "error");
    assert!(p["auth_url"].is_null());
    let r = r.lock().unwrap();
    assert_eq!((r.closed, r.commits, r.polls), (1, 0, 0));
}
#[test]
fn cancel_during_exchange() {
    let (mut h, r) = opened("pending");
    h.ok(CALLBACK, callback());
    let p = h.ok(POLL, session());
    assert_eq!(p["status"], "pending");
    assert!(p["auth_url"].is_null());
    h.ok(CANCEL, session());
    assert_eq!(h.ok(POLL, session())["status"], "error");
    let r = r.lock().unwrap();
    assert_eq!((r.closed, r.exchanges, r.commits), (1, 1, 0));
}
#[test]
fn expiry_disposes_pending_and_finished() {
    for done in [false, true] {
        let (mut h, r) = opened("");
        if done {
            h.ok(CANCEL, session());
        }
        let sessions = h.sessions.as_mut().unwrap();
        sessions.expire(Instant::now() + Duration::from_secs(901));
        assert_eq!(sessions.pending(), 0);
        assert_eq!(h.ok(POLL, session()), h.ok(POLL, named("unknown")));
        assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
        assert_eq!(r.lock().unwrap().closed, 1);
    }
}
#[test]
fn short_idle_interval_preserves_waiter() {
    let (mut h, r) = opened("");
    h.sessions
        .as_mut()
        .unwrap()
        .expire(Instant::now() + Duration::from_secs(60));
    assert_eq!(h.ok(POLL, session())["status"], "pending");
    assert_eq!(r.lock().unwrap().closed, 0);
}
#[test]
fn dropping_registry_closes_listener() {
    let (mut h, r) = setup("");
    h.ok(START, json!({"name":"demo"}));
    drop(h);
    let r = r.lock().unwrap();
    assert_eq!((r.listeners, r.closed), (1, 1));
}
#[test]
fn duplicate_does_not_prepare_second_attempt() {
    let (mut h, r) = opened("");
    h.error(START, start(), 4090);
    assert_eq!(r.lock().unwrap().starts, 1);
    h.ok(CANCEL, session());
    let next = h.ok(START, start());
    assert_ne!(next["session_id"], ID);
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    assert_eq!(h.sessions.as_ref().unwrap().pending(), 1);
}
#[test]
fn limit_counts_only_active_records() {
    let (mut h, r) = opened("");
    for i in 0..12 {
        let name = format!("extra{i}");
        h.user["mcp_servers"][&name] = json!({"url":support::URL});
        let p = json!({"name":name});
        if i == 11 {
            h.error(START, p.clone(), 4090);
            assert_eq!(r.lock().unwrap().starts, 12);
            h.ok(CANCEL, session());
        }
        h.ok(START, p);
    }
    assert_eq!(h.sessions.as_ref().unwrap().pending(), 12);
    drop(h);
    assert_eq!(r.lock().unwrap().closed, 13);
}
#[test]
fn completed_history_is_bounded() {
    let (mut h, r) = opened("");
    h.ok(CANCEL, session());
    for _ in 0..128 {
        let result = h.ok(START, start());
        h.ok(CANCEL, named(result["session_id"].as_str().unwrap()));
    }
    assert_eq!(h.ok(POLL, session()), h.ok(POLL, named("absent")));
    assert_eq!(r.lock().unwrap().closed, 129);
}
#[test]
fn replacement_stops_stale_attempt() {
    let (mut h, r) = opened("");
    h.user["mcp_servers"]["demo"]["timeout"] = json!(10);
    let result = h.ok(START, start());
    assert_ne!(result["session_id"], ID);
    assert_eq!(r.lock().unwrap().closed, 1);
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
}
#[test]
fn old_id_cannot_be_reissued() {
    let (mut h, r) = opened("reuse");
    h.ok(CANCEL, session());
    h.error(START, start(), 5024);
    assert_eq!(h.ok(POLL, session())["status"], "error");
    assert_eq!(r.lock().unwrap().closed, 2);
}
#[test]
fn rejected_provider_output_is_released() {
    for mode in [
        "issuer",
        "url",
        "userinfo",
        "state",
        "duplicate",
        "verifier",
        "fragment",
        "bad_redirect",
        "bad_method",
        "bad_challenge",
        "id",
    ] {
        let (mut h, r) = setup(mode);
        h.error(START, start(), 5024);
        assert_eq!(h.sessions.as_ref().unwrap().pending(), 0);
        assert_eq!(r.lock().unwrap().closed, 1, "{mode}");
    }
}
#[test]
fn prepare_failure_has_no_session() {
    let (mut h, r) = setup("no_url");
    h.error(START, start(), 5024);
    assert_eq!(h.sessions.as_ref().unwrap().pending(), 0);
    assert_eq!(r.lock().unwrap().closed, 0);
}
#[test]
fn pending_worker_cannot_claim_success_until_callback() {
    let (mut h, r) = opened("premature");
    assert_eq!(h.ok(POLL, session())["status"], "error");
    let r = r.lock().unwrap();
    assert_eq!((r.commits, r.closed), (0, 1));
}
#[test]
fn exchange_or_commit_failure_is_final() {
    for mode in ["exchange_fail", "conflict", "failed"] {
        let (mut h, r) = opened(mode);
        h.ok(CALLBACK, callback());
        let status = h.ok(POLL, session());
        assert_eq!(status["status"], "error");
        assert_eq!(h.ok(POLL, session()), status);
        assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
        let r = r.lock().unwrap();
        assert_eq!((r.exchanges, r.commits, r.closed), (1, 0, 1));
    }
}
#[test]
fn listener_cannot_bypass_callback_validation() {
    let (mut h, r) = setup("wrong_listener");
    h.ok(START, json!({"name":"demo"}));
    assert_eq!(h.ok(POLL, session())["status"], "error");
    let r = r.lock().unwrap();
    assert_eq!((r.exchanges, r.commits, r.closed), (0, 0, 1));
}
#[test]
fn relay_cannot_receive_backend_redirect() {
    let (mut h, r) = opened("listener");
    assert_eq!(h.ok(POLL, session())["status"], "error");
    assert_eq!(r.lock().unwrap().exchanges, 0);
}
#[test]
fn revocation_after_preparation_cleans_up() {
    let (mut h, r) = setup("");
    h.mode = "during";
    h.error(START, start(), 4001);
    assert_eq!(h.sessions.as_ref().unwrap().pending(), 0);
    let r = r.lock().unwrap();
    assert_eq!((r.starts, r.closed), (1, 1));
}
