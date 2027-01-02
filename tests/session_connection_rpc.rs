#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/connection_cards.rs"]
pub mod support;
use client::{actor, Handler};
use fixture::json;
use fixture::{root, Value};
use support::*;
fn target() -> Target {
    Target::new("mail", "mcp", "authorize")
}
fn id() -> Value {
    query(session(), "op-1")
}
fn reply(v: Value) -> Value {
    answer(session(), "op-1", v)
}
fn card() -> Setup {
    let f = setup();
    f.register(vec![target()]);
    f
}
#[test]
fn detached_cannot_read() {
    let mut f = card();
    let mut a = actor(&["read"]);
    a.detach(&root());
    assert_eq!(
        f.mount().connection_card(&a, STATUS, &id()),
        Err(Failure::NotOwner)
    );
    assert_eq!(f.backend.checks.get(), 0);
}
#[test]
fn attached_but_revoked() {
    let mut f = card();
    f.host.revoked = true;
    error(f.send(STATUS, id()), 4001, "not_owner");
    assert_eq!(f.backend.checks.get(), 0);
}
#[test]
fn wrong_session_has_no_access() {
    let mut f = card();
    let mut p = id();
    p["owner"]["session_id"] = json!("other");
    error(f.send(WAKE, p), 4001, "not_owner");
    assert!(f.backend.events.is_empty());
}
#[test]
fn other_subject_cannot_claim_registry() {
    let mut f = card();
    let mut a = client::AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"other","capabilities":["session:read"]}),
        false,
    )
    .unwrap();
    a.attach(&root(), 0, |_, _, _| true).unwrap();
    assert_eq!(
        f.mount().connection_card(&a, STATUS, &id()),
        Err(Failure::NotOwner)
    );
    assert_eq!(f.backend.checks.get(), 0);
}
#[test]
fn stale_generation() {
    let mut f = card();
    f.backend.permission.generation = 3;
    error(f.send(WAKE, id()), 4001, "not_owner");
    assert!(f.backend.events.is_empty());
}
#[test]
fn changed_generation_prevents_answer() {
    let mut f = card();
    f.backend.revoke_at = 2;
    error(
        f.send(RESPOND, reply(json!({"settled_by":"continue"}))),
        4001,
        "not_owner",
    );
    f.backend.revoke_at = usize::MAX;
    assert_eq!(f.ok(STATUS, id())["settled"], false);
    assert!(f.backend.events.is_empty());
}
#[test]
fn foreign_profile_cannot_register() {
    let f = setup();
    let op = ConnectionOperation::new("op", vec![target()], &root(), "other", 10.).unwrap();
    assert!(matches!(f.cards.register(op), Err(Failure::NotOwner)));
}
#[test]
fn invalid_action_rejected_before_install() {
    let f = setup();
    let op = ConnectionOperation::new(
        "op",
        vec![Target::new("mail", "plugin", "bogus")],
        &root(),
        "work",
        10.,
    )
    .unwrap();
    assert!(matches!(
        f.cards.register(op),
        Err(Failure::InvalidResponse)
    ));
    f.register(vec![target()]);
}
#[test]
fn same_id_in_two_registries() {
    let mut f = card();
    let account_card = f.start();
    assert_eq!(f.ok(STATUS, id())["targets"][0]["kind"], "mcp");
    f.ok(RESPOND, reply(json!({"settled_by":"continue"})));
    error(f.send(STATUS, id()), 4004, "unknown_operation");
    assert_eq!(f.ok(STATUS, query(account(), "op-1")), account_card);
}
#[test]
fn cannot_route_session_to_account() {
    let mut f = card();
    error(
        f.send(STATUS, query(account(), "op-1")),
        4004,
        "unknown_operation",
    );
    assert_eq!(f.ok(STATUS, id())["op_id"], "op-1");
}
#[test]
fn cannot_create_session_operation() {
    let mut f = setup();
    error(
        f.send(CONNECT, request(session())),
        4004,
        "unknown_operation",
    );
    assert_eq!(f.backend.ids, 0);
}
#[test]
fn explicit_reconnect_required() {
    let mut f = card();
    let mut p = request(session());
    p["reconnect"] = json!(false);
    error(f.send(CONNECT, p), 4000, "invalid_params");
    assert!(f.backend.events.is_empty());
}
#[test]
fn pending_link_is_preserved() {
    let mut f = card();
    error(
        f.send(CONNECT, request(session())),
        4002,
        "link_still_valid",
    );
    assert_eq!(f.ok(STATUS, id())["targets"][0]["state"], "pending");
}
#[test]
fn wrong_target_preserves_all() {
    let mut f = setup();
    let h = f.register(vec![target()]);
    fail(&h, "mail");
    let mut p = request(session());
    p["connectors"] = json!(["mail", "other"]);
    error(f.send(CONNECT, p), 4004, "unknown_target");
    assert_eq!(f.ok(STATUS, id())["targets"][0]["state"], "failed");
}
#[test]
fn wrong_alias_or_repair_id() {
    let mut f = card();
    for k in ["alias", "connection_id"] {
        let mut p = request(session());
        p[k] = json!("other");
        error(f.send(CONNECT, p), 4004, "unknown_target");
    }
}
#[test]
fn mixed_kinds_refused_atomically() {
    let mut f = setup();
    let h = f.register(vec![target(), Target::new("drive", "plugin", "install")]);
    fail(&h, "mail");
    fail(&h, "drive");
    let mut p = request(session());
    p["connectors"] = json!(["mail", "drive"]);
    error(f.send(CONNECT, p), 4000, "invalid_params");
    assert!(f.ok(STATUS, id())["targets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["state"] == "failed"));
}
#[test]
fn local_retry_without_remote_connectors() {
    let mut f = setup();
    let h = f.register(vec![target()]);
    fail(&h, "mail");
    f.backend.permission.available = false;
    let v = f.ok(CONNECT, request(session()));
    assert_eq!(v["targets"][0]["state"], "initiated");
    assert_eq!(f.backend.events[0].0, Signal::Retry);
    assert_eq!(f.backend.events[0].2["seq"], v["seq"]);
    assert_eq!(f.backend.events[0].2["owner"], session());
}
#[test]
fn remote_retry_requires_remote_access() {
    let mut f = setup();
    let h = f.register(vec![Target::new("mail", "connector", "connect")]);
    fail(&h, "mail");
    f.backend.permission.available = false;
    error(
        f.send(CONNECT, request(session())),
        4031,
        "connectors_unavailable",
    );
    assert!(f.backend.events.is_empty());
}
#[test]
fn expired_connector_retried() {
    let mut f = setup();
    let h = f.register(vec![Target::new("mail", "connector", "connect")]);
    {
        let mut op = h.lock().unwrap();
        op.transition("mail", TargetState::Initiated, Actor::BackendWatcher, None)
            .unwrap();
        op.transition("mail", TargetState::Expired, Actor::Clock, None)
            .unwrap();
    }
    let v = f.ok(CONNECT, request(session()));
    assert_eq!(v["targets"][0]["state"], "initiated");
}
#[test]
fn status_and_events_redact_diagnostics() {
    let mut f = setup();
    let mut t = target();
    t.detail = "Authorization: Bearer abcdefghijklmnop".into();
    t.instructions = t.detail.clone();
    t.server_instructions = t.detail.clone();
    t.connection_id = Some("private-id".into());
    f.register(vec![t]);
    let v = f.ok(STATUS, id());
    assert!(!v.to_string().contains("abcdefghijklmnop"));
    f.ok(WAKE, id());
    let event = &f.backend.events[0].2;
    assert!(!event.to_string().contains("abcdefghijklmnop"));
    assert_eq!(event["targets"][0]["connection_id"], "private-id");
}
#[test]
fn account_event_excludes_connection_id() {
    use amateras_agent::tui_gateway::connector_payload::{snapshot, update};
    let mut t = Target::new("mail", "connector", "connect");
    t.connection_id = Some("private-id".into());
    let op = ConnectionOperation::new("a", vec![t], "account:a", "work", 10.).unwrap();
    assert_eq!(
        snapshot(&op).unwrap()["targets"][0]["connection_id"],
        "private-id"
    );
    assert!(!update(&op, &account())
        .unwrap()
        .to_string()
        .contains("private-id"));
}
#[test]
fn read_only_policy_allows_status() {
    let mut f = card();
    f.backend.permission.manage = false;
    assert_eq!(f.ok(STATUS, id())["settled"], false);
    for (m, p) in [
        (WAKE, id()),
        (RESPOND, reply(json!({"settled_by":"continue"}))),
        (CONNECT, request(session())),
    ] {
        error(f.send(m, p), 4031, "connectors_unavailable");
    }
    assert!(f.backend.events.is_empty());
}
#[test]
fn forged_or_ambiguous_answers_cannot_mutate() {
    let mut f = card();
    let before = f.ok(STATUS, id());
    let skip = json!({"name":"mail","status":"skipped"});
    for result in [
        json!({}),
        json!({"settled_by":"deadline"}),
        json!({"targets":[skip,skip]}),
        json!({"targets":[{"name":"mail","status":"approved"}]}),
        json!({"targets":[{"name":"mail","status":"skipped","env":{"TOKEN":"secret"}}]}),
        json!({"targets":[skip,{"name":"other","status":"skipped"}]}),
    ] {
        error(f.send(RESPOND, reply(result)), 4002, "invalid_answer");
    }
    assert_eq!(f.ok(STATUS, id()), before);
    assert!(f.backend.events.is_empty());
}
#[test]
fn skip_closes_and_replay_is_refused() {
    let mut f = card();
    let p = reply(json!({"targets":[{"name":"mail","status":"skipped"}]}));
    assert_eq!(f.ok(RESPOND, p.clone())["settled"], true);
    error(f.send(RESPOND, p), 4004, "unknown_operation");
    assert_eq!(f.backend.events.len(), 1);
    assert_eq!(f.backend.events[0].2["targets"][0]["state"], "skipped");
}
#[test]
fn stale_answer_cannot_close_replacement() {
    let mut f = setup();
    let old = f.register(vec![target()]);
    assert!(f.cards.close_session(&old));
    let new = f
        .cards
        .register(ConnectionOperation::new("op-2", vec![target()], &root(), "work", 10.).unwrap())
        .unwrap();
    assert!(!f.cards.close_session(&old));
    error(
        f.send(RESPOND, reply(json!({"settled_by":"continue"}))),
        4004,
        "unknown_operation",
    );
    assert!(!new.lock().unwrap().settled());
    assert_eq!(f.ok(STATUS, query(session(), "op-2"))["op_id"], "op-2");
}
