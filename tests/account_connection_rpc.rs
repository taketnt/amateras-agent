#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/connection_cards.rs"]
pub mod support;
use client::{actor, Handler};
use fixture::json;
use support::*;
fn list() -> fixture::Value {
    json!({"owner":account()})
}
fn id() -> fixture::Value {
    query(account(), "op-1")
}
#[test]
fn defaults_and_remote_fields() {
    let mut f = setup();
    f.backend.rows = Ok(vec![
        json!({"connector":"mail"}),
        json!({"connector":"drive","connected":true,"disabledTools":["write"],"statusReason":"Authorization: Bearer abcdefghijklmnop"}),
    ]);
    let v = f.ok(LIST, list());
    assert_eq!(v["available"], true);
    assert_eq!(v["connectors"][0]["enabled"], true);
    assert_eq!(v["connectors"][0]["connected"], false);
    assert_eq!(
        v["connectors"][1]["gateway_disabled_tools"],
        json!(["write"])
    );
    assert!(!v.to_string().contains("abcdefghijklmnop"));
}
#[test]
fn unavailable_does_not_query() {
    for (available, manage) in [(true, false), (false, true)] {
        let mut f = setup();
        f.backend.permission.available = available;
        f.backend.permission.manage = manage;
        assert_eq!(
            f.ok(LIST, list()),
            json!({"available":false,"connectors":[]})
        );
        error(
            f.send(CONNECT, request(account())),
            4031,
            "connectors_unavailable",
        );
        assert_eq!((f.backend.ids, f.backend.reads.get()), (0, 0));
    }
}
#[test]
fn empty_catalog_is_available() {
    let mut f = setup();
    f.backend.rows = Ok(vec![]);
    assert_eq!(
        f.ok(LIST, list()),
        json!({"available":true,"connectors":[]})
    );
}
#[test]
fn invalid_catalog_rejects_whole_page() {
    for row in [
        json!({"connector":"mail"}),
        json!({"connector":"../unsafe"}),
        json!({"connector":"other","connected":42}),
    ] {
        let mut f = setup();
        f.backend.rows.as_mut().unwrap().push(row);
        error(f.send(LIST, list()), 5034, "invalid_connector_response");
    }
}
#[test]
fn host_failure_has_static_reason() {
    let mut f = setup();
    f.backend.rows = Err(Failure::Failed);
    error(f.send(LIST, list()), 5034, "connector_request_failed");
}
#[test]
fn ownership_change_discards_page() {
    let mut f = setup();
    f.backend.revoke_at = 2;
    error(f.send(LIST, list()), 4001, "not_owner");
    assert_eq!(f.backend.reads.get(), 1);
}
#[test]
fn revoked_before_creation() {
    let mut f = setup();
    f.backend.revoke_at = 2;
    error(f.send(CONNECT, request(account())), 4001, "not_owner");
    assert!(f.backend.events.is_empty());
    f.backend.revoke_at = usize::MAX;
    error(f.send(STATUS, id()), 4004, "unknown_operation");
}
#[test]
fn invalid_clock() {
    let mut f = setup();
    f.backend.now = f64::NAN;
    error(
        f.send(CONNECT, request(account())),
        5034,
        "connector_request_failed",
    );
    assert_eq!(f.backend.ids, 0);
}
#[test]
fn read_cannot_control() {
    let mut f = setup();
    f.start();
    let a = actor(&["read"]);
    for (m, p) in [
        (CONNECT, request(account())),
        (WAKE, id()),
        (
            RESPOND,
            answer(account(), "op-1", json!({"settled_by":"continue"})),
        ),
    ] {
        assert_eq!(f.mount().connection_card(&a, m, &p), Err(Failure::NotOwner));
    }
    assert!(f.mount().connection_card(&a, STATUS, &id()).is_ok());
    assert_eq!(f.backend.events.len(), 1);
}
#[test]
fn explicit_owner_required() {
    let mut f = setup();
    for v in [
        json!({}),
        json!({"owner":{"type":"account","session_id":"fake"}}),
        json!({"owner":{"type":"profile"}}),
    ] {
        assert_eq!(
            f.mount().connection_card(&actor(&["read"]), LIST, &v),
            Err(Failure::Invalid)
        );
    }
    assert_eq!(f.backend.checks.get(), 0);
}
#[test]
fn invalid_requests_do_not_allocate() {
    let mut f = setup();
    for mut p in [
        json!({"connectors":[]}),
        json!({"connectors":["mail","mail"]}),
        json!({"connectors":["mail","drive"],"alias":"work"}),
        json!({"connectors":["mail","drive"],"connection_id":"c1"}),
        json!({"connectors":["mail"],"connection_id":" "}),
    ] {
        p["owner"] = account();
        assert_eq!(
            f.mount()
                .connection_card(&actor(&["read", "control"]), CONNECT, &p),
            Err(Failure::Invalid)
        );
    }
    assert_eq!(f.backend.ids, 0);
}
#[test]
fn prepare_once_and_poll() {
    let mut f = setup();
    let v = f.start();
    assert_eq!(v["op_id"], "op-1");
    assert_eq!(v["targets"][0]["action"], "connect");
    assert_eq!(f.start(), v);
    assert_eq!(f.ok(STATUS, id()), v);
    assert_eq!(f.backend.events.len(), 1);
    assert_eq!(f.backend.events[0].0, Signal::Prepare);
    assert_eq!(f.backend.events[0].2["owner"], account());
}
#[test]
fn wake_is_only_a_signal() {
    let mut f = setup();
    let v = f.start();
    assert_eq!(f.ok(WAKE, id()), json!({"status":"ok"}));
    assert_eq!(f.ok(STATUS, id()), v);
    assert_eq!(f.backend.events[1].0, Signal::Wake);
    assert!(std::sync::Arc::ptr_eq(&f.handle(), &f.backend.events[1].1));
}
#[test]
fn alias_is_part_of_identity() {
    let mut f = setup();
    let mut p = request(account());
    p["alias"] = json!("home");
    let v = f.ok(CONNECT, p.clone());
    assert_eq!(v["targets"][0]["alias"], "home");
    assert_eq!(f.ok(CONNECT, p.clone()), v);
    p["alias"] = json!("work");
    assert_ne!(f.ok(CONNECT, p)["op_id"], v["op_id"]);
}
#[test]
fn repair_id_is_private() {
    let mut f = setup();
    let mut p = request(account());
    p["connection_id"] = json!("private-id");
    let v = f.ok(CONNECT, p.clone());
    assert!(!v.to_string().contains("private-id"));
    assert!(!f.backend.events[0].2.to_string().contains("private-id"));
    assert_eq!(f.ok(CONNECT, p), v);
}
#[test]
fn cannot_merge_partially_overlapping_cards() {
    let mut f = setup();
    let v = f.start();
    error(
        f.send(
            CONNECT,
            json!({"owner":account(),"connectors":["mail","drive"]}),
        ),
        4000,
        "invalid_params",
    );
    assert_eq!(f.ok(STATUS, id()), v);
    assert_eq!(f.backend.events.len(), 1);
}
#[test]
fn failure_retries_same_operation() {
    let mut f = setup();
    f.start();
    fail(&f.handle(), "mail");
    let v = f.ok(CONNECT, request(account()));
    assert_eq!(v["op_id"], "op-1");
    assert_eq!(v["targets"][0]["state"], "initiated");
    assert_eq!(f.backend.events[1].0, Signal::Retry);
    assert_eq!(f.ok(CONNECT, request(account())), v);
    assert_eq!(f.backend.events.len(), 2);
}
#[test]
fn deadline_closes_once() {
    let mut f = setup();
    let v = f.start();
    f.backend.now = v["deadline_at"].as_f64().unwrap();
    for m in [STATUS, WAKE] {
        error(f.send(m, id()), 4004, "unknown_operation");
    }
    assert_eq!(f.backend.events.len(), 2);
    assert_eq!(f.backend.events[1].0, Signal::Expired);
    assert_eq!(f.backend.events[1].2["settled_by"], "deadline");
}
#[test]
fn closed_card_cannot_wake() {
    let mut f = setup();
    f.start();
    assert!(f.cards.close_account(&f.handle()));
    assert_ne!(f.start()["op_id"], "op-1");
    error(f.send(WAKE, id()), 4004, "unknown_operation");
}
#[test]
fn skip_one_then_continue() {
    let mut f = setup();
    f.ok(
        CONNECT,
        json!({"owner":account(),"connectors":["mail","drive"]}),
    );
    let v = f.ok(
        RESPOND,
        answer(
            account(),
            "op-1",
            json!({"targets":[{"name":"drive","status":"skipped"}]}),
        ),
    );
    assert_eq!(v["settled"], false);
    assert_eq!(f.ok(STATUS, id())["targets"][1]["state"], "skipped");
    let done = f.ok(
        RESPOND,
        answer(account(), "op-1", json!({"settled_by":"continue"})),
    );
    assert_eq!(done["settled"], true);
    assert_eq!(f.backend.events[2].0, Signal::Answer);
    error(f.send(STATUS, id()), 4004, "unknown_operation");
}
