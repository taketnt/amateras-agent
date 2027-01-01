#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/browser_management.rs"]
pub mod support;
use amateras_agent::browser::session_lifecycle::cleanup_profile_browsers;
use fixture::{json, root};
use std::time::Duration;
use support::*;
fn start() -> App {
    let mut a = setup();
    a.allow(&[ALT, OTHER]);
    a.backend.launched = Ok(Some(ALT.into()));
    a
}
#[test]
fn default_variants_use_owned_ipv4() {
    for p in [
        json!({"action":"connect"}),
        json!({"action":"connect","url":null}),
        connect(""),
        connect("   "),
        connect("localhost:9222/json"),
        connect("ws://localhost:9222/json/version"),
        connect(V4),
    ] {
        let mut a = setup();
        a.allow(&[V4, WS]);
        a.discover(WS);
        let r = a.ok(p);
        assert_eq!(r["connected"], true);
        assert_eq!(r["messages"].as_array().unwrap().len(), 1);
        assert_eq!(a.backend.probes, [(V4.to_owned(), Duration::from_secs(2))]);
        assert_eq!(a.backend.launches, 0);
        a.unchanged();
    }
}
#[test]
fn unsupported_launch_does_not_change_override() {
    let mut a = setup();
    a.existing();
    let r = a.ok(connect(V4));
    assert_eq!(r["connected"], false);
    assert_eq!(r["url"], V4);
    assert_eq!(a.backend.launches, 1);
    assert!(a.backend.flushes.is_empty());
    a.unchanged();
}
#[test]
fn unowned_ipv4_is_not_contacted() {
    let mut a = setup();
    let ws = "ws://[::1]:9222/devtools/browser/abc";
    a.allow(&[V6, ws]);
    a.discover(ws);
    let v = a.ok(connect(V4));
    assert_eq!(v["url"], "ws://[::1]:9222");
    assert_eq!(a.backend.probes.len(), 1);
    assert_eq!(a.backend.probes[0].0, V6);
}
#[test]
fn ipv6_after_owned_ipv4_miss() {
    let mut a = setup();
    let ws = "ws://[::1]:9222/devtools/browser/abc";
    a.allow(&[V4, V6, ws]);
    a.backend.replies.push_back(Ok(None));
    a.discover(ws);
    a.ok(connect(V4));
    assert_eq!(a.backend.probes[0].0, V4);
    assert_eq!(a.backend.probes[1].0, V6);
    assert_eq!(a.backend.launches, 0);
    assert_eq!(a.browsers.endpoints.live(HOME), Some(ws));
}
#[test]
fn no_progress_event_without_session() {
    let mut a = start();
    a.discover(OTHER);
    let r = a.ok(connect(V4));
    assert_eq!(r["messages"].as_array().unwrap().len(), 2);
    assert!(a.backend.events.is_empty());
}
#[test]
fn session_progress_is_scoped_and_public() {
    let mut a = start();
    a.discover(OTHER);
    let r = a.ok(scoped(connect(V4)));
    assert_eq!(a.backend.events.len(), 2);
    for (n, (sid, event)) in a.backend.events.iter().enumerate() {
        assert_eq!(sid, &root());
        assert_eq!(event["level"], "info");
        assert_eq!(event["message"], r["messages"][n]);
        assert!(!event.to_string().contains("other-id"));
    }
}
#[test]
fn missing_browser_emits_failure() {
    let mut a = setup();
    let r = a.ok(scoped(connect(V4)));
    assert_eq!(r["connected"], false);
    assert_eq!(a.backend.events.last().unwrap().1["level"], "error");
}
#[test]
fn no_launch_on_nondefault() {
    let mut a = start();
    a.unavailable(connect(ALT));
    assert_eq!(a.backend.launches, 0);
    assert!(a.backend.waits.is_empty());
}
#[test]
fn approved_alternate_port_polls_only_that_port() {
    let mut a = start();
    a.backend.replies.extend([Ok(None), Ok(None)]);
    a.discover(OTHER);
    let r = a.ok(connect(V4));
    assert_eq!(r["url"], "ws://127.0.0.1:9431");
    assert_eq!(a.backend.launches, 1);
    assert_eq!(a.backend.waits, vec![Duration::from_millis(500); 2]);
    assert_eq!(
        a.backend.probes,
        vec![(ALT.into(), Duration::from_secs(1)); 3]
    );
    assert_eq!(a.browsers.endpoints.live(HOME), Some(OTHER));
}
#[test]
fn launch_refusal_does_not_retry() {
    let mut a = start();
    a.backend.launched = Err(Failure::Denied);
    a.denied(connect(V4));
    assert_eq!(a.backend.launches, 1);
    assert!(a.backend.probes.is_empty() && a.backend.waits.is_empty());
}
#[test]
fn launched_origin_must_be_local_discovery() {
    for url in [
        "https://outside.invalid",
        WS,
        "127.0.0.1:9431?token=private",
        "http://user@localhost:9222",
    ] {
        let mut a = start();
        a.backend.launched = Ok(Some(url.into()));
        a.unavailable(connect(V4));
        assert!(a.backend.probes.is_empty() && a.backend.waits.is_empty());
    }
}
#[test]
fn unowned_launch_not_probed() {
    let mut a = start();
    a.backend.owned.clear();
    assert_eq!(a.ok(connect(V4))["connected"], false);
    assert!(a.backend.probes.is_empty());
    assert!(a.backend.flushes.is_empty());
}
#[test]
fn wait_budget_is_bounded() {
    let mut a = start();
    a.existing();
    let r = a.ok(connect(V4));
    assert_eq!(r["connected"], false);
    assert_eq!(a.backend.probes.len(), 20);
    assert_eq!(a.backend.now, Duration::from_secs(10));
    a.unchanged();
}
#[test]
fn stalled_clock_cannot_loop() {
    let mut a = start();
    a.backend.stalled = true;
    assert_eq!(a.ok(connect(V4))["connected"], false);
    assert_eq!(a.backend.probes.len(), 20);
    assert_eq!(a.backend.now, Duration::ZERO);
}
#[test]
fn late_answer_is_not_published() {
    let mut a = start();
    a.existing();
    a.backend.cost = Duration::from_secs(11);
    a.discover(OTHER);
    assert_eq!(a.ok(connect(V4))["connected"], false);
    a.unchanged();
    assert!(a.backend.waits.is_empty());
}
#[test]
fn final_probe_is_clamped_to_remaining_time() {
    let mut a = start();
    a.backend.cost = Duration::from_millis(850);
    a.ok(connect(V4));
    assert_eq!(
        a.backend.probes.last().unwrap().1,
        Duration::from_millis(550)
    );
}
#[test]
fn no_fallback_on_discovery_failure() {
    let mut a = start();
    a.allow(&[V4]);
    a.backend.replies.push_back(Err(Failure::Unavailable));
    a.unavailable(connect(V4));
    assert_eq!(a.backend.launches, 0);
}
#[test]
fn ownership_change_after_discovery() {
    let mut a = start();
    a.existing();
    a.backend.revoke_at = 3;
    a.discover(OTHER);
    a.denied(connect(ALT));
    assert_eq!(a.backend.probes.len(), 1);
    assert!(a.backend.flushes.is_empty());
    a.unchanged();
}
#[test]
fn revoked_before_launch_stops_progress() {
    let mut a = start();
    a.backend.revoke_at = 5;
    a.denied(scoped(connect(V4)));
    assert_eq!(a.backend.events.len(), 1);
    assert_eq!(a.backend.launches, 0);
}
#[test]
fn revoked_during_first_flush_blocks_publication() {
    let mut a = start();
    a.existing();
    a.backend.revoke_on_flush = true;
    a.denied(connect(OTHER));
    a.unchanged();
    assert_eq!(a.backend.flushes, [(HOME.to_owned(), 1)]);
}
#[test]
fn listener_ownership_rechecked_at_publication() {
    let mut a = start();
    a.existing();
    a.backend.lose_on_flush = true;
    a.denied(connect(OTHER));
    a.unchanged();
    assert_eq!(a.backend.flushes, [(HOME.to_owned(), 1)]);
}
#[test]
fn disconnect_reverts_to_config_without_probing() {
    let mut a = setup();
    a.existing();
    a.backend.config = ALT.into();
    assert_eq!(a.ok(disconnect()), json!({"connected":false}));
    assert!(a.browsers.endpoints.live(HOME).is_none());
    assert_eq!(a.browsers.endpoints.generation(HOME), 2);
    assert_eq!(a.ok(json!({}))["url"], ALT);
    assert!(a.backend.probes.is_empty());
}
#[test]
fn flush_before_and_after_each_swap() {
    let mut a = start();
    a.existing();
    a.ok(connect(OTHER));
    a.ok(disconnect());
    assert_eq!(
        a.backend.flushes,
        [
            (HOME.into(), 1),
            (HOME.into(), 2),
            (HOME.into(), 2),
            (HOME.into(), 3)
        ]
    );
}
#[test]
fn profile_disconnect_leaves_other_profile_running() {
    let mut a = setup();
    a.existing();
    a.browsers
        .endpoints
        .set("other", Some(OTHER), |_, _| true)
        .unwrap();
    for h in [HOME, "other"] {
        a.browsers
            .sessions
            .publish(h, "task", session(h, "shared", 1))
            .unwrap();
        assert!(a.browsers.supervisors(h).attached("task", "page"));
    }
    a.ok(disconnect());
    assert_eq!(a.backend.retired, [(HOME.into(), false)]);
    assert!(a.browsers.sessions.session_for_task(HOME, "task").is_none());
    assert!(a.browsers.supervisors(HOME).get("task").is_none());
    assert!(a
        .browsers
        .supervisors("other")
        .get("task")
        .unwrap()
        .active());
    assert_eq!(a.browsers.endpoints.live("other"), Some(OTHER));
    assert_eq!(
        a.browsers
            .sessions
            .session_for_task("other", "task")
            .unwrap()
            .name,
        "other"
    );
}
#[test]
fn shared_launcher_released_only_once() {
    let mut a = start();
    for key in ["a", "a::local", "b@1"] {
        a.browsers
            .sessions
            .publish(HOME, key, session(key, "one", 1))
            .unwrap();
    }
    a.ok(connect(OTHER));
    assert_eq!(a.backend.retired.len(), 3);
    assert_eq!(
        a.backend.retired.iter().filter(|(_, last)| *last).count(),
        1
    );
    assert!(a.browsers.sessions.profile_keys(HOME).is_empty());
}
#[test]
fn failed_connect_preserves_live_sessions() {
    let mut a = start();
    a.browsers
        .sessions
        .publish(HOME, "task", session("t", "x", 2))
        .unwrap();
    a.browsers.supervisors(HOME).attached("task", "p");
    a.unavailable(connect(ALT));
    assert_eq!(a.browsers.sessions.profile_keys(HOME), [("task".into(), 2)]);
    assert!(a.browsers.supervisors(HOME).get("task").is_some());
    assert!(a.backend.retired.is_empty());
}
#[test]
fn stale_cleanup_does_not_touch_replacement() {
    let mut a = setup();
    let s = &mut a.browsers.sessions;
    s.publish(HOME, "task", session("old", "x", 1)).unwrap();
    let selected = s.profile_keys(HOME);
    s.release(HOME, "task", 1).unwrap();
    s.publish(HOME, "task", session("new", "x", 2)).unwrap();
    assert_eq!(
        cleanup_profile_browsers(s, HOME, &selected, |_, _| panic!("wrong generation")),
        0
    );
    assert_eq!(s.session_for_task(HOME, "task").unwrap().name, "new");
}
#[test]
fn empty_profile_cleanup_is_idempotent() {
    let mut a = setup();
    a.ok(disconnect());
    a.ok(disconnect());
    assert!(a.backend.retired.is_empty());
    assert!(a.browsers.endpoints.live(HOME).is_none());
}
