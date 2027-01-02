#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/browser_management.rs"]
pub mod support;
use client::{actor, link, rpc, Handler, Host};
use fixture::{json, root};
use support::*;
#[test]
fn default_status_is_read_only() {
    let mut a = setup();
    assert_eq!(a.ok(json!({})), json!({"connected":false,"url":""}));
    a.clean();
    assert_eq!(a.browsers.endpoints.generation(HOME), 0);
}
#[test]
fn unmounted_is_not_generic() {
    let r = rpc(&mut link(), &mut Host::default(), METHOD, json!({}));
    assert_eq!(r["error"]["message"], "unknown_method");
}
#[test]
fn status_prefers_live_without_config_read() {
    let mut a = setup();
    a.backend.env = ALT.into();
    a.existing();
    assert_eq!(
        a.ok(scoped(json!({"action":"status"}))),
        json!({"connected":true,"url":"ws://127.0.0.1:9222"})
    );
    assert_eq!(a.backend.reads.get(), 0);
    a.clean();
}
#[test]
fn env_then_config_no_network() {
    let mut a = setup();
    a.backend.env = format!(" {ALT} ");
    a.backend.config = V6.into();
    assert_eq!(a.ok(json!({}))["url"], ALT);
    a.backend.env = " ".into();
    assert_eq!(a.ok(json!({}))["url"], V6);
    assert_eq!(a.backend.reads.get(), 2);
    a.clean();
}
#[test]
fn invalid_override_does_not_expose_or_fall_through() {
    let mut a = setup();
    a.backend.config = ALT.into();
    for raw in [
        "http://remote.invalid",
        "https://user:secret@localhost:9222",
        "ws://localhost:9222?secret",
        "file:///secret",
    ] {
        a.backend.env = raw.into();
        assert_eq!(a.ok(json!({})), json!({"connected":false,"url":""}));
    }
    a.clean();
}
#[test]
fn malformed_params_never_enter_backend() {
    let mut a = setup();
    for p in [
        json!({"action":"delete"}),
        json!({"url":true}),
        json!({"profile":3}),
        json!({"home":HOME}),
        json!({"session_id":false}),
        json!({"manage":true}),
    ] {
        a.error(p, 4001, "invalid_params");
    }
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn foreign_profile() {
    let mut a = setup();
    a.error(json!({"profile":"other"}), 4001, "profile_mismatch");
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn home_subject_and_profile_bound() {
    for field in ["home", "profile", "subject"] {
        let mut a = setup();
        match field {
            "profile" => a.backend.binding.profile = "other".into(),
            "subject" => a.backend.binding.subject = "other".into(),
            _ => a.backend.binding.home = " ".into(),
        }
        a.denied(json!({}));
        a.denied(connect(WS));
        a.denied(disconnect());
        assert_eq!(a.backend.reads.get(), 0);
        a.clean();
    }
}
#[test]
fn remote_cannot_mutate() {
    let mut a = setup();
    a.backend.binding.local = false;
    a.existing();
    a.allow(&[OTHER]);
    assert_eq!(a.ok(json!({}))["connected"], true);
    a.denied(connect(OTHER));
    a.denied(disconnect());
    a.unchanged();
    a.clean();
}
#[test]
fn managed_policy_denial() {
    let mut a = setup();
    a.backend.binding.manage = false;
    a.denied(connect(V4));
    a.denied(disconnect());
    assert_eq!(a.ok(json!({}))["connected"], false);
    a.clean();
}
#[test]
fn read_only_connection() {
    let mut a = setup();
    let user = actor(&["read"]);
    let mut m = a.mount();
    assert!(m.browser_manage(&user, &json!({})).is_ok());
    for p in [connect(WS), disconnect()] {
        assert_eq!(m.browser_manage(&user, &p), Err(Failure::Denied));
    }
    a.clean();
}
#[test]
fn control_alone_cannot_mutate() {
    let mut a = setup();
    assert_eq!(
        a.mount().browser_manage(&actor(&["control"]), &connect(WS)),
        Err(Failure::Denied)
    );
    a.clean();
}
#[test]
fn detached_or_wrong_session() {
    let mut a = setup();
    let mut user = actor(&["read", "control"]);
    user.detach(&root());
    assert_eq!(
        a.mount().browser_manage(&user, &scoped(connect(WS))),
        Err(Failure::Denied)
    );
    a.denied(json!({"action":"connect","session_id":"other"}));
    a.clean();
}
#[test]
fn revoked_owner() {
    let mut a = setup();
    a.host.revoked = true;
    a.denied(scoped(json!({})));
    a.denied(scoped(disconnect()));
    a.clean();
}
#[test]
fn status_loses_authority() {
    let mut a = setup();
    a.backend.revoke_at = 2;
    a.backend.config = WS.into();
    a.denied(json!({}));
    a.clean();
}
#[test]
fn invalid_urls_are_never_probed() {
    let mut a = setup();
    for raw in [
        "file://localhost",
        "http://example.invalid",
        "ws://127.0.0.2",
        "http://localhost.evil:9222",
        "http://[::2]:9222",
        "http://@localhost",
        "wss://localhost:0",
        "ws://localhost:65536",
        "http://localhost:-1",
        "localhost:9222/x",
        "localhost:9222?token=private",
        "localhost:9222#secret",
        "localhost:9222\\x",
        "\nlocalhost",
        "http://localhost:9222/devtools/browser/abc",
        "ws://localhost:9222/devtools/browser/",
        "ws://localhost:9222/devtools/browser/a/b",
        "ws://localhost:9222/devtools/browser/%2e",
        "http://localhost:9222/json/version/",
    ] {
        a.error(connect(raw), 4015, "invalid_browser_endpoint");
    }
    a.clean();
}
#[test]
fn ws_direct_no_discovery_no_identifier_in_reply() {
    let mut a = setup();
    a.allow(&[WS]);
    let v = a.ok(connect(WS));
    assert_eq!(v, json!({"connected":true,"url":"ws://127.0.0.1:9222"}));
    a.unchanged();
    assert!(a.backend.probes.is_empty());
    assert_eq!(a.backend.launches, 0);
}
#[test]
fn unowned_concrete_refused() {
    let mut a = setup();
    a.existing();
    a.denied(connect(OTHER));
    a.unchanged();
    a.clean();
}
#[test]
fn discovery_requires_inventory() {
    let mut a = setup();
    a.existing();
    a.unavailable(connect(ALT));
    a.unchanged();
    a.clean();
}
#[test]
fn explicit_nondefault_discovery() {
    let mut a = setup();
    a.allow(&[ALT, OTHER]);
    a.discover(OTHER);
    assert_eq!(
        a.ok(connect("127.0.0.1:9431/json/version")),
        json!({"connected":true,"url":"ws://127.0.0.1:9431"})
    );
    assert_eq!(a.browsers.endpoints.live(HOME), Some(OTHER));
    assert_eq!(a.backend.probes[0].0, ALT);
}
#[test]
fn secure_discovery_preserves_tls() {
    let mut a = setup();
    let origin = "https://localhost:443";
    let endpoint = "wss://localhost:443/devtools/browser/abc";
    a.allow(&[origin, endpoint]);
    a.discover(endpoint);
    assert_eq!(
        a.ok(connect("HTTPS://LOCALHOST/json"))["url"],
        "wss://localhost:443"
    );
}
#[test]
fn discovery_cannot_change_authority_or_scheme() {
    for url in [
        WS,
        "wss://127.0.0.1:9431/devtools/browser/id",
        "ws://localhost:9431/devtools/browser/id",
        "ws://127.0.0.1:9431/devtools/page/id",
        "ws://127.0.0.1:9431/devtools/browser/id?secret",
    ] {
        let mut a = setup();
        a.existing();
        a.allow(&[ALT, url]);
        a.discover(url);
        a.unavailable(connect(ALT));
        a.unchanged();
        assert!(a.backend.flushes.is_empty());
    }
}
#[test]
fn origin_access_does_not_grant_endpoint() {
    let mut a = setup();
    a.allow(&[ALT]);
    a.discover(OTHER);
    a.denied(connect(ALT));
    assert!(a.backend.flushes.is_empty());
}
#[test]
fn missing_document_field() {
    let mut a = setup();
    a.allow(&[ALT]);
    a.backend
        .replies
        .push_back(Ok(Some(json!({"error":"private"}))));
    a.unavailable(connect(ALT));
}
#[test]
fn status_ignores_request_url() {
    let mut a = setup();
    a.backend.config = V4.into();
    assert_eq!(a.ok(json!({"action":"status","url":OTHER}))["url"], V4);
    a.clean();
}
