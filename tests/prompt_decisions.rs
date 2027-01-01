#[path = "transfer/prompts.rs"]
pub mod fixture;
use fixture::*;

fn resolve(t: &mut PendingControls, p: &Value, kind: &str) -> ControlResult {
    t.respond(&actor(), kind, p, 11.0, |subject, sid, g, id, v| {
        assert_eq!((subject, sid, g), ("user", "s", 3));
        assert_eq!(id, p["prompt_id"].as_str().unwrap());
        match v {
            Response::Approval(choice, include) => {
                assert_eq!(format!("{choice:?}").to_lowercase(), p["choice"]);
                if let Some(indices) = include {
                    assert!(indices.windows(2).all(|v| v[0] < v[1]));
                }
            }
            Response::Clarify(answer) => assert_eq!(
                answer,
                p["answer"].as_str().filter(|s| !s.trim().is_empty())
            ),
        }
        Ok(true)
    })
}
fn rejected(t: &mut PendingControls, p: &Value, kind: &str) {
    assert!(t
        .respond(&actor(), kind, p, 11.0, |_, _, _, _, _| panic!())
        .is_err());
    assert_eq!(t.snapshot(11.0, |_| true).unwrap().len(), 1);
}

mod approval_flow {
    use super::*;
    #[test]
    fn accept() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert_eq!(
            resolve(&mut t, &p, "approval").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn retry() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        resolve(&mut t, &p, "approval").unwrap();
        assert_eq!(
            t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, _| panic!())
                .unwrap()["status"],
            "already_resolved"
        );
    }
    #[test]
    fn events() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        resolve(&mut t, &p, "approval").unwrap();
        let e = t.take_events();
        assert_eq!(e.len(), 2);
        assert_eq!(e[1]["type"], "approval.settled");
        assert_eq!(e[1]["payload"]["prompt_id"], p["prompt_id"]);
    }
    #[test]
    fn racing() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert_eq!(
            t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, _| Ok(false))
                .unwrap()["status"],
            "already_resolved"
        );
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn error() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert!(t
            .respond(&actor(), "approval", &p, 11.0, |_, _, _, _, _| Err(
                AuthorityRefusal::new("busy")
            ))
            .is_err());
        assert_eq!(t.take_events().len(), 1);
        resolve(&mut t, &p, "approval").unwrap();
    }
    #[test]
    fn expire() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert_eq!(
            t.respond(&actor(), "approval", &p, 26.0, |_, _, _, _, _| panic!())
                .unwrap()["status"],
            "already_resolved"
        );
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn nan() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert!(t
            .respond(&actor(), "approval", &p, f64::NAN, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn wrong_kind() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        assert!(t
            .respond(&actor(), "unknown", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn closed() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let mut a = actor();
        a.close();
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn detached() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let mut a = actor();
        a.detach("s");
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn renew() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        t.advance(4).unwrap();
        assert!(t
            .respond(&actor(), "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn read() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!(["session:read"]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn other() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!(["session:read", "session:respond"]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn submit() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!(["session:read", "session:submit"]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn control() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!(["session:read", "session:control"]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn empty() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!([]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn operator() {
        let mut t = controls();
        card(&mut t);
        let p = decision();
        let a = actor_with(json!(["session:read", "session:operator"]));
        assert!(t
            .respond(&a, "approval", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
}

mod approval_params {
    use super::*;
    #[test]
    fn session() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["session_id"] = json!("other");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn no_session() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["session_id"] = json!(null);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn old() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!(2);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn later() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!(4);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn negative() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!(-1);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn fraction() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!(3.1);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn string() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!("3");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn missing() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["execution_generation"] = json!(null);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn blank() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["prompt_id"] = json!(" ");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn nil() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["prompt_id"] = json!(null);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn number() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["prompt_id"] = json!(1);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn profile() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["profile"] = json!("other");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn spoof() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["user_id"] = json!("user");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn extra() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["id"] = json!("a");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn cap() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["capabilities"] = json!([]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn other_field() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["answer"] = json!("once");
        rejected(&mut t, &p, "approval");
    }
}

mod clarify_flow {
    use super::*;
    #[test]
    fn accept() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert_eq!(
            resolve(&mut t, &p, "clarify").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn retry() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        resolve(&mut t, &p, "clarify").unwrap();
        assert_eq!(
            t.respond(&actor(), "clarify", &p, 11.0, |_, _, _, _, _| panic!())
                .unwrap()["status"],
            "already_resolved"
        );
    }
    #[test]
    fn events() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        resolve(&mut t, &p, "clarify").unwrap();
        let e = t.take_events();
        assert_eq!(e.len(), 2);
        assert_eq!(e[1]["type"], "clarify.settled");
        assert_eq!(e[1]["payload"]["prompt_id"], p["prompt_id"]);
    }
    #[test]
    fn racing() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert_eq!(
            t.respond(&actor(), "clarify", &p, 11.0, |_, _, _, _, _| Ok(false))
                .unwrap()["status"],
            "already_resolved"
        );
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn error() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert!(t
            .respond(&actor(), "clarify", &p, 11.0, |_, _, _, _, _| Err(
                AuthorityRefusal::new("busy")
            ))
            .is_err());
        assert_eq!(t.take_events().len(), 1);
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn expire() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert_eq!(
            t.respond(&actor(), "clarify", &p, 26.0, |_, _, _, _, _| panic!())
                .unwrap()["status"],
            "already_resolved"
        );
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn nan() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert!(t
            .respond(&actor(), "clarify", &p, f64::NAN, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn wrong_kind() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        assert!(t
            .respond(&actor(), "unknown", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn closed() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let mut a = actor();
        a.close();
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn detached() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let mut a = actor();
        a.detach("s");
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn renew() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        t.advance(4).unwrap();
        assert!(t
            .respond(&actor(), "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
    }
    #[test]
    fn read() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!(["session:read"]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn other() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!(["session:read", "session:approve"]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn submit() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!(["session:read", "session:submit"]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn control() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!(["session:read", "session:control"]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn empty() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!([]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn operator() {
        let mut t = controls();
        question(&mut t);
        let p = reply();
        let a = actor_with(json!(["session:read", "session:operator"]));
        assert!(t
            .respond(&a, "clarify", &p, 11.0, |_, _, _, _, _| panic!())
            .is_err());
        assert_eq!(t.take_events().len(), 1);
    }
}

mod clarify_params {
    use super::*;
    #[test]
    fn session() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["session_id"] = json!("other");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn no_session() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["session_id"] = json!(null);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn old() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!(2);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn later() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!(4);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn negative() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!(-1);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn fraction() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!(3.1);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn string() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!("3");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn missing() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["execution_generation"] = json!(null);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn blank() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["prompt_id"] = json!(" ");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn nil() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["prompt_id"] = json!(null);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn number() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["prompt_id"] = json!(1);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn profile() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["profile"] = json!("other");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn spoof() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["user_id"] = json!("user");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn extra() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["id"] = json!("a");
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn cap() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["capabilities"] = json!([]);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn other_field() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["choice"] = json!("once");
        rejected(&mut t, &p, "clarify");
    }
}

mod choices {
    use super::*;
    #[test]
    fn once() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("once");
        assert_eq!(
            resolve(&mut t, &p, "approval").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn session() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("session");
        assert_eq!(
            resolve(&mut t, &p, "approval").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn permanent() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("always");
        assert_eq!(
            resolve(&mut t, &p, "approval").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn deny() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("deny");
        assert_eq!(
            resolve(&mut t, &p, "approval").unwrap()["status"],
            "resolved"
        );
    }
    #[test]
    fn upper() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("ONCE");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn whitespace() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(" once ");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn empty() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn blank() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(" ");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn yes() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("yes");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn negative() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!("no");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn nil() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(null);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn boolean() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(true);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn number() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(1);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn array() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!(["once"]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn object() {
        let mut t = controls();
        card(&mut t);
        let mut p = decision();
        p["choice"] = json!({"choice":"once"});
        rejected(&mut t, &p, "approval");
    }
}

mod selection {
    use super::*;
    #[test]
    fn one() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([1]);
        t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, a| {
            let Response::Approval(Choice::Once, Some(v)) = a else {
                panic!()
            };
            assert_eq!(v, [1]);
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn third() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([3]);
        t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, a| {
            let Response::Approval(Choice::Once, Some(v)) = a else {
                panic!()
            };
            assert_eq!(v, [3]);
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn reverse() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([3, 1]);
        t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, a| {
            let Response::Approval(Choice::Once, Some(v)) = a else {
                panic!()
            };
            assert_eq!(v, [1, 3]);
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn repeat() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([1, 1, 3, 3]);
        t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, a| {
            let Response::Approval(Choice::Once, Some(v)) = a else {
                panic!()
            };
            assert_eq!(v, [1, 3]);
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn both() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([1, 3]);
        t.respond(&actor(), "approval", &p, 11.0, |_, _, _, _, a| {
            let Response::Approval(Choice::Once, Some(v)) = a else {
                panic!()
            };
            assert_eq!(v, [1, 3]);
            Ok(true)
        })
        .unwrap();
    }
    #[test]
    fn empty() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn nil() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!(null);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn obj() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!({});
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn scalar() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!(1);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn string() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!("1");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn foreign() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([2]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn mixed() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([1, 2]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn zero() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([0]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn negative() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([-1]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn float() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([1.5]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn flag() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([true]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn nested() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([[1]]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn nil_item() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!([null]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn text() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["include"] = json!(["1"]);
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn deny() {
        let mut t = controls();
        jobs(&mut t);
        let mut p = decision();
        p["choice"] = json!("deny");
        resolve(&mut t, &p, "approval").unwrap();
    }
}

mod restriction {
    use super::*;
    #[test]
    fn edit_session() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"edit":{}})).unwrap();
        p["choice"] = json!("session");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn edit_always() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"edit":{}})).unwrap();
        p["choice"] = json!("always");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn smart_session() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"smart_denied":true})).unwrap();
        p["choice"] = json!("session");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn smart_always() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"smart_denied":true})).unwrap();
        p["choice"] = json!("always");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn session() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"allow_session":false})).unwrap();
        p["choice"] = json!("session");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn always() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"allow_permanent":false})).unwrap();
        p["choice"] = json!("always");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn jobs_once() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"jobs":[{"index":1}]})).unwrap();
        p["choice"] = json!("once");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn jobs_session() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"jobs":[{"index":1}]})).unwrap();
        p["choice"] = json!("session");
        rejected(&mut t, &p, "approval");
    }
    #[test]
    fn jobs_always() {
        let mut t = controls();
        let mut p = decision();
        approve(&mut t, json!({"jobs":[{"index":1}]})).unwrap();
        p["choice"] = json!("always");
        rejected(&mut t, &p, "approval");
    }
}

mod answers {
    use super::*;
    #[test]
    fn skip() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn spaces() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("   ");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn tab() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("\t");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn wide() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("　");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn newlines() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("\n");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn trim() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("  yes  ");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn japanese() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("回答");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn many() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("a,b");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn emoji() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("🌸");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn multiline() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("a\nb");
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn bool() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!(false);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn nil() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!(null);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn number() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!(42);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn array() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!(["a"]);
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn object() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!({"answer":"a"});
        rejected(&mut t, &p, "clarify");
    }
    #[test]
    fn limit() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("あ".repeat(16384));
        resolve(&mut t, &p, "clarify").unwrap();
    }
    #[test]
    fn over() {
        let mut t = controls();
        question(&mut t);
        let mut p = reply();
        p["answer"] = json!("あ".repeat(16385));
        rejected(&mut t, &p, "clarify");
    }
}
