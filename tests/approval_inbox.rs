#[path = "transfer/prompts.rs"]
pub mod fixture;
#[path = "transfer/approval_queue.rs"]
pub mod support;
use fixture::*;
use support::*;
fn native(case: &str, choice: Choice) {
    let mut p = controls();
    let mut a = data("a");
    match case {
        "once_only" => {
            a["allow_session"] = json!(false);
            a["allow_permanent"] = json!(false)
        }
        "session_only" => a["allow_permanent"] = json!(false),
        "edit" => a["edit"] = json!({"path":"file"}),
        "smart" => a["smart_denied"] = json!(true),
        _ => (),
    }
    let first = open(&mut p, "route", a);
    let second = open(&mut p, "route", data("b"));
    let sibling = open(&mut p, "else", data("c"));
    let q = p.gateway_queue(11.).unwrap();
    assert_eq!(q.pending_ids("route"), ["a", "b"]);
    let id = match case {
        "unknown" => "missing",
        "blank" => "",
        "other_route" => "c",
        _ => "a",
    };
    let who = match case {
        "actor" => sender("room", "other"),
        "scope" => sender("other", "sender"),
        _ => owner(),
    };
    let observer = q.observe("route", "a").unwrap();
    if case != "early" {
        q.card_rendered("route", "a", case != "truncated");
    }
    if case == "text_only" {
        q.restrict_text("route", "a")
    }
    let result = q.answer_card("route", id, &who, true, choice);
    let deny_only = matches!(case, "early" | "truncated" | "text_only");
    let unsupported = matches!(case, "once_only" | "edit" | "smart");
    if matches!(
        case,
        "actor" | "scope" | "unknown" | "blank" | "other_route"
    ) || deny_only && choice != Choice::Deny
    {
        assert_eq!(result, Ok(false));
    } else if unsupported && choice == Choice::Session {
        assert_eq!(result, Err("invalid_params"));
    } else {
        assert_eq!(result, Ok(true));
        let actual = match choice {
            Choice::Always if unsupported => Choice::Once,
            Choice::Always if case == "session_only" => Choice::Session,
            c => c,
        };
        assert_eq!(first.try_recv().unwrap(), expected_answer(actual));
        assert_eq!(observer.try_recv().unwrap(), expected_answer(actual));
        assert!(!q
            .answer_card("route", "a", &owner(), true, Choice::Deny)
            .unwrap());
        assert!(!q.acknowledged("route", "a"));
        assert!(q.observe("route", "a").is_none());
        assert_eq!(q.pending_ids("route"), ["b"]);
        assert_eq!(
            submit(&mut p, decision(), 11.).unwrap()["status"],
            "already_resolved"
        );
        assert_eq!(
            p.take_events()
                .iter()
                .filter(|v| v["type"] == "approval.settled")
                .count(),
            1
        );
    }
    assert!(first.try_recv().is_err() && observer.try_recv().is_err());
    assert!(second.try_recv().is_err() && sibling.try_recv().is_err())
}
fn typed(case: &str, choice: Choice) {
    let mut p = controls();
    let first = open(&mut p, "r", data("z"));
    let mut other = data("a");
    other["allow_permanent"] = json!(false);
    let second = open(&mut p, "r", other);
    let sibling = open(&mut p, "s", data("b"));
    let q = p.gateway_queue(11.).unwrap();
    if case == "restricted" {
        q.restrict_text("r", "a")
    }
    if case == "card_only" {
        q.card_rendered("r", "a", false)
    }
    if case == "withdrawn" {
        assert!(q.withdraw("r", "a", "removed"))
    }
    let who = if case == "foreign" {
        sender("room", "foreign")
    } else {
        owner()
    };
    let ids = vec![
        "z".into(),
        "a".into(),
        "b".into(),
        "missing".into(),
        "z".into(),
    ];
    let mut reply = reply_text(&ids, choice);
    if case == "include" {
        reply.include = Some(&[1])
    }
    if case == "reason" {
        reply.reason = Some("理由")
    }
    let result = q.answer_text("r", &who, reply);
    if matches!(case, "foreign" | "include") || case == "restricted" && choice != Choice::Deny {
        assert!(result.is_err());
        assert_eq!(q.pending_ids("r"), ["z", "a"]);
        assert!(first.try_recv().is_err() && second.try_recv().is_err())
    } else {
        let expected = if choice == Choice::Always {
            Choice::Session
        } else {
            choice
        };
        let outcome = |choice| Settlement::Answer {
            choice,
            include: None,
            reason: (case == "reason").then(|| "理由".into()),
        };
        assert_eq!(first.try_recv().unwrap(), outcome(choice));
        if case == "withdrawn" {
            assert_eq!(result.unwrap(), [choice]);
            assert_eq!(
                second.try_recv().unwrap(),
                Settlement::Withdrawn("removed".into())
            )
        } else {
            assert_eq!(result.unwrap(), [choice, expected]);
            assert_eq!(second.try_recv().unwrap(), outcome(expected))
        }
        assert_eq!(q.blocking_count(), 1);
        assert!(q
            .answer_text("r", &owner(), reply_text(&ids, choice))
            .unwrap()
            .is_empty())
    }
    assert!(sibling.try_recv().is_err());
    assert_eq!(q.pending_ids("s"), ["b"])
}
macro_rules! cases {
 ($check:ident,$($case:ident),*)=>{$(
    mod $case{
      use super::*;
      #[test]fn once(){$check(stringify!($case),Choice::Once)}
      #[test]fn session(){$check(stringify!($case),Choice::Session)}
      #[test]fn always(){$check(stringify!($case),Choice::Always)}
      #[test]fn deny(){$check(stringify!($case),Choice::Deny)}
    }
 )*}
}
cases!(
    native,
    early,
    truncated,
    text_only,
    actor,
    scope,
    other_route,
    unknown,
    blank,
    once_only,
    session_only,
    edit,
    smart,
    visible
);
cases!(typed, restricted, card_only, withdrawn, foreign, include, reason, standard);

#[test]
fn background_lease_survives_turn_but_not_revocation() {
    let registry = Registry::default();
    let lease = registry.acquire("r", Some(Arc::new(|_| Ok(()))));
    let mut p = controls();
    let fg = open(&mut p, "r", data("z"));
    let bg = p
        .register_gateway(request("r", &data("a"), Some(&lease)), 10., Value::clone)
        .unwrap();
    let q = p.gateway_queue(10.).unwrap();
    let obs = q.observe("r", "a").unwrap();
    assert_eq!(q.end_turn("r"), 1);
    assert_eq!(
        fg.try_recv().unwrap(),
        Settlement::Withdrawn("turn_ended".into())
    );
    assert!(bg.try_recv().is_err());
    assert_eq!(q.blocking_count(), 1);
    registry.revoke_session("other");
    assert!(q.acknowledged("r", "a"));
    registry.revoke_session("r");
    assert_eq!(
        bg.try_recv().unwrap(),
        Settlement::Withdrawn("dispatch_ended".into())
    );
    assert_eq!(
        obs.try_recv().unwrap(),
        Settlement::Withdrawn("dispatch_ended".into())
    );
    assert_eq!(q.blocking_count(), 0);
    assert_eq!(replay(&mut p, 11.), json!([]));
    assert_eq!(p.take_events().len(), 4);
}

#[test]
fn lease_and_route_must_match_before_publish() {
    let reg = Registry::default();
    let lease = reg.acquire("r", Some(Arc::new(|_| Ok(()))));
    let mut p = controls();
    for route in ["", " ", "other"] {
        assert!(p
            .register_gateway(request(route, &data("a"), Some(&lease)), 10., Value::clone)
            .is_err());
    }
    lease.release();
    assert!(p
        .register_gateway(request("r", &data("a"), Some(&lease)), 10., Value::clone)
        .is_err());
    assert!(p.take_events().is_empty())
}
#[test]
fn advance_wakes_all_waiters_and_rejects_old_generation() {
    let mut p = controls();
    let rx = open(&mut p, "r", data("a"));
    let observe = p.gateway_queue(10.).unwrap().observe("r", "a").unwrap();
    p.advance(4).unwrap();
    assert_eq!(
        rx.try_recv().unwrap(),
        Settlement::Withdrawn("owner_ended".into())
    );
    assert_eq!(
        observe.try_recv().unwrap(),
        Settlement::Withdrawn("owner_ended".into())
    );
    let next = open(&mut p, "r", data("a"));
    assert!(submit(&mut p, decision(), 11.).is_err());
    assert!(next.try_recv().is_err());
    let mut current = decision();
    current["execution_generation"] = json!(4);
    assert_eq!(submit(&mut p, current, 11.).unwrap()["status"], "resolved");
    assert_eq!(next.try_recv().unwrap(), expected_answer(Choice::Once));
}
#[test]
fn optional_schedule_and_required_approval() {
    let mut p = controls();
    let mut a = data("a");
    a["kind"] = json!("schedule");
    a["pattern_key"] = json!("cron_create");
    a["allow_session"] = json!(false);
    let optional = open(&mut p, "r", a);
    let required = open(&mut p, "r", data("b"));
    let q = p.gateway_queue(10.).unwrap();
    assert_eq!(q.blocking_count(), 1);
    assert_eq!(q.dismiss_optional("wrong", "input"), 0);
    assert_eq!(q.dismiss_optional("r", "input"), 1);
    assert_eq!(
        optional.try_recv().unwrap(),
        Settlement::Withdrawn("input".into())
    );
    assert!(required.try_recv().is_err());
    assert_eq!(q.blocking_count(), 1);
}
#[test]
fn selection_is_scoped_to_displayed_job_indices() {
    let mut p = controls();
    let mut a = data("a");
    a["jobs"] = json!([{"index":1},{"index":3}]);
    let rx = open(&mut p, "r", a);
    let q = p.gateway_queue(10.).unwrap();
    let ids = vec!["a".to_string()];
    let mut reply = reply_text(&ids, Choice::Once);
    reply.include = Some(&[2]);
    assert!(q.answer_text("r", &owner(), reply).is_err());
    let mut reply = reply_text(&ids, Choice::Once);
    reply.include = Some(&[]);
    assert_eq!(q.answer_text("r", &owner(), reply).unwrap(), [Choice::Once]);
    assert_eq!(
        rx.try_recv().unwrap(),
        Settlement::Answer {
            choice: Choice::Once,
            include: Some(vec![]),
            reason: None
        }
    )
}
