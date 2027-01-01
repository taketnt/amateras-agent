#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::gateway::session_busy_controls::*;
fn turn() -> RunningTurn<'static> {
    RunningTurn {
        sid: "s",
        epoch: 4,
        generation: 3,
        managed: false,
        goal_active: true,
    }
}
fn message() -> Value {
    json!({"session_id":"s","execution_generation":3,"text":"  next  "})
}
fn dispatch(v: &str, p: &Value, d: Delivery) -> ControlResult {
    correct(
        &actor(),
        &turn(),
        v,
        p,
        |_| Ok("prepared".into()),
        |sid, g, verb, content, y| {
            assert_eq!((sid, g, verb, content), ("s", 3, v, "prepared"));
            assert_eq!(y, v == "steer" && p["voice_aside"].is_null());
            Ok(d)
        },
    )
}
fn file(path: &str, mime: &str) -> Value {
    json!({"media":[{"path":path}],"media_types":[mime]})
}

mod steer {
    use super::*;
    #[test]
    fn status() {
        assert_eq!(
            dispatch("steer", &message(), Delivery::Accepted(None)).unwrap()["status"],
            "queued"
        );
    }
    #[test]
    fn ticket() {
        assert_eq!(
            dispatch(
                "steer",
                &message(),
                Delivery::Accepted(Some("token".into()))
            )
            .unwrap()["submission_id"],
            "token"
        );
    }
    #[test]
    fn raw() {
        assert_eq!(
            dispatch("steer", &message(), Delivery::Accepted(None)).unwrap()["text"],
            "  next  "
        );
    }
    #[test]
    fn unknown() {
        let r = dispatch("steer", &message(), Delivery::Unconfirmed).unwrap();
        assert_eq!(r["status"], "rejected");
        assert!(r.get("delivered").is_none());
    }
    #[test]
    fn rejected() {
        let r = dispatch("steer", &message(), Delivery::Rejected).unwrap();
        assert_eq!(r["delivered"], false);
        assert_eq!(r["authority_epoch"], 4);
    }
    #[test]
    fn latched() {
        assert_eq!(
            dispatch("steer", &message(), Delivery::Latched).unwrap()["status"],
            "queued"
        );
    }
    #[test]
    fn voice() {
        let mut p = message();
        p["voice_aside"] = json!({"heard":true});
        dispatch("steer", &p, Delivery::Accepted(None)).unwrap();
    }
    #[test]
    fn empty_prepared() {
        reject(
            correct(
                &actor(),
                &turn(),
                "steer",
                &message(),
                |_| Ok(" ".into()),
                |_, _, _, _, _| panic!(),
            ),
            "invalid_params",
        );
    }
    #[test]
    fn prepare_failure() {
        reject(
            correct(
                &actor(),
                &turn(),
                "steer",
                &message(),
                |_| Err(AuthorityRefusal::new("bad_file")),
                |_, _, _, _, _| panic!(),
            ),
            "bad_file",
        );
    }
    #[test]
    fn delivery_error() {
        reject(
            correct(
                &actor(),
                &turn(),
                "steer",
                &message(),
                |_| Ok("msg".into()),
                |_, _, _, _, _| Err(AuthorityRefusal::new("not_ready")),
            ),
            "not_ready",
        );
    }
}

mod steer_params {
    use super::*;
    #[test]
    fn blank() {
        let mut p = message();
        p["text"] = json!(" ");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn empty() {
        let mut p = message();
        p["text"] = json!("");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn nil() {
        let mut p = message();
        p["text"] = json!(null);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn bool_text() {
        let mut p = message();
        p["text"] = json!(true);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn object() {
        let mut p = message();
        p["text"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn number() {
        let mut p = message();
        p["text"] = json!(1);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn list() {
        let mut p = message();
        p["text"] = json!([]);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn session() {
        let mut p = message();
        p["session_id"] = json!("other");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn missing() {
        let mut p = message();
        p["session_id"] = json!(null);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn profile() {
        let mut p = message();
        p["profile"] = json!("other");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn generation() {
        let mut p = message();
        p["execution_generation"] = json!(2);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn later() {
        let mut p = message();
        p["execution_generation"] = json!(4);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn flag() {
        let mut p = message();
        p["execution_generation"] = json!(false);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn string() {
        let mut p = message();
        p["execution_generation"] = json!("3");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn fraction() {
        let mut p = message();
        p["execution_generation"] = json!(3.1);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn zero() {
        let mut p = message();
        p["execution_generation"] = json!(0);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn negative() {
        let mut p = message();
        p["execution_generation"] = json!(-1);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn attachments() {
        let mut p = message();
        p["attachments"] = json!([]);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn non_list() {
        let mut p = message();
        p["attachments"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn overflow() {
        let mut p = message();
        p["attachments"] = json!([{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn extra() {
        let mut p = message();
        p["payload"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn actor_id() {
        let mut p = message();
        p["user_id"] = json!("x");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn key() {
        let mut p = message();
        p["key"] = json!("busy");
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn epoch() {
        let mut p = message();
        p["authority_epoch"] = json!(4);
        assert!(correct(
            &actor(),
            &turn(),
            "steer",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
}

mod redirect {
    use super::*;
    #[test]
    fn status() {
        assert_eq!(
            dispatch("redirect", &message(), Delivery::Accepted(None)).unwrap()["status"],
            "redirected"
        );
    }
    #[test]
    fn ticket() {
        assert_eq!(
            dispatch(
                "redirect",
                &message(),
                Delivery::Accepted(Some("token".into()))
            )
            .unwrap()["submission_id"],
            "token"
        );
    }
    #[test]
    fn raw() {
        assert_eq!(
            dispatch("redirect", &message(), Delivery::Accepted(None)).unwrap()["text"],
            "  next  "
        );
    }
    #[test]
    fn unknown() {
        let r = dispatch("redirect", &message(), Delivery::Unconfirmed).unwrap();
        assert_eq!(r["status"], "rejected");
        assert!(r.get("delivered").is_none());
    }
    #[test]
    fn rejected() {
        let r = dispatch("redirect", &message(), Delivery::Rejected).unwrap();
        assert_eq!(r["delivered"], false);
        assert_eq!(r["authority_epoch"], 4);
    }
    #[test]
    fn latched() {
        reject(
            dispatch("redirect", &message(), Delivery::Latched),
            "execution_not_ready",
        );
    }
    #[test]
    fn voice() {
        let mut p = message();
        p["voice_aside"] = json!({"heard":true});
        dispatch("redirect", &p, Delivery::Accepted(None)).unwrap();
    }
    #[test]
    fn empty_prepared() {
        reject(
            correct(
                &actor(),
                &turn(),
                "redirect",
                &message(),
                |_| Ok(" ".into()),
                |_, _, _, _, _| panic!(),
            ),
            "invalid_params",
        );
    }
    #[test]
    fn prepare_failure() {
        reject(
            correct(
                &actor(),
                &turn(),
                "redirect",
                &message(),
                |_| Err(AuthorityRefusal::new("bad_file")),
                |_, _, _, _, _| panic!(),
            ),
            "bad_file",
        );
    }
    #[test]
    fn delivery_error() {
        reject(
            correct(
                &actor(),
                &turn(),
                "redirect",
                &message(),
                |_| Ok("msg".into()),
                |_, _, _, _, _| Err(AuthorityRefusal::new("not_ready")),
            ),
            "not_ready",
        );
    }
}

mod redirect_params {
    use super::*;
    #[test]
    fn blank() {
        let mut p = message();
        p["text"] = json!(" ");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn empty() {
        let mut p = message();
        p["text"] = json!("");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn nil() {
        let mut p = message();
        p["text"] = json!(null);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn bool_text() {
        let mut p = message();
        p["text"] = json!(true);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn object() {
        let mut p = message();
        p["text"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn number() {
        let mut p = message();
        p["text"] = json!(1);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn list() {
        let mut p = message();
        p["text"] = json!([]);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn session() {
        let mut p = message();
        p["session_id"] = json!("other");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn missing() {
        let mut p = message();
        p["session_id"] = json!(null);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn profile() {
        let mut p = message();
        p["profile"] = json!("other");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn generation() {
        let mut p = message();
        p["execution_generation"] = json!(2);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn later() {
        let mut p = message();
        p["execution_generation"] = json!(4);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn flag() {
        let mut p = message();
        p["execution_generation"] = json!(false);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn string() {
        let mut p = message();
        p["execution_generation"] = json!("3");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn fraction() {
        let mut p = message();
        p["execution_generation"] = json!(3.1);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn zero() {
        let mut p = message();
        p["execution_generation"] = json!(0);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn negative() {
        let mut p = message();
        p["execution_generation"] = json!(-1);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn attachments() {
        let mut p = message();
        p["attachments"] = json!([]);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn non_list() {
        let mut p = message();
        p["attachments"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn overflow() {
        let mut p = message();
        p["attachments"] = json!([{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn extra() {
        let mut p = message();
        p["payload"] = json!({});
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn actor_id() {
        let mut p = message();
        p["user_id"] = json!("x");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn key() {
        let mut p = message();
        p["key"] = json!("busy");
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn epoch() {
        let mut p = message();
        p["authority_epoch"] = json!(4);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
    #[test]
    fn file_ref() {
        let mut p = message();
        p["attachments"] = json!([{"path":"/file","mime":"image/png"}]);
        assert!(correct(
            &actor(),
            &turn(),
            "redirect",
            &p,
            |_| panic!(),
            |_, _, _, _, _| panic!()
        )
        .is_err());
    }
}

mod buffer {
    use super::*;
    #[test]
    fn order() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        l.latch(&t, "two").unwrap();
        let mut seen = Vec::new();
        assert_eq!(
            l.adopt(&t, |s| {
                seen.push(s.to_owned());
                Ok(())
            })
            .unwrap(),
            2
        );
        assert_eq!(seen, ["one", "two"]);
    }
    #[test]
    fn once() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        l.adopt(&t, |_| Ok(())).unwrap();
        assert_eq!(l.adopt(&t, |_| panic!()).unwrap(), 0);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        assert_eq!(l.discard(&t), 1);
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn same_text() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        l.latch(&t, "one").unwrap();
        assert_eq!(l.adopt(&t, |_| Ok(())).unwrap(), 2);
    }
    #[test]
    fn unknown() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        l.latch(&t, "two").unwrap();
        reject(
            l.adopt(&t, |_| Err(AuthorityRefusal::new("unknown"))),
            "unknown",
        );
        assert_eq!(
            l.adopt(&t, |s| {
                assert_eq!(s, "two");
                Ok(())
            })
            .unwrap(),
            1
        );
    }
    #[test]
    fn failure() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        assert!(l
            .adopt(&t, |_| Err(AuthorityRefusal::new("unknown")))
            .is_err());
        assert_eq!(l.adopt(&t, |_| panic!()).unwrap(), 0);
    }
    #[test]
    fn advance() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        l.discard(&t);
        let newer = RunningTurn {
            generation: 4,
            ..turn()
        };
        l.latch(&newer, "new").unwrap();
        assert_eq!(l.discard(&newer), 1);
    }
}

mod fence_epoch {
    use super::*;
    #[test]
    fn adopt() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 5, ..turn() };
        assert!(l.adopt(&other, |_| panic!()).is_err());
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 5, ..turn() };
        assert_eq!(l.discard(&other), 0);
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn latch() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 5, ..turn() };
        assert!(l.latch(&other, "two").is_err());
        assert_eq!(l.discard(&t), 1);
    }
}

mod fence_old_epoch {
    use super::*;
    #[test]
    fn adopt() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 2, ..turn() };
        assert!(l.adopt(&other, |_| panic!()).is_err());
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 2, ..turn() };
        assert_eq!(l.discard(&other), 0);
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn latch() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn { epoch: 2, ..turn() };
        assert!(l.latch(&other, "two").is_err());
        assert_eq!(l.discard(&t), 1);
    }
}

mod fence_session {
    use super::*;
    #[test]
    fn adopt() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            sid: "other",
            ..turn()
        };
        assert!(l.adopt(&other, |_| panic!()).is_err());
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            sid: "other",
            ..turn()
        };
        assert_eq!(l.discard(&other), 0);
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn latch() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            sid: "other",
            ..turn()
        };
        assert!(l.latch(&other, "two").is_err());
        assert_eq!(l.discard(&t), 1);
    }
}

mod fence_older {
    use super::*;
    #[test]
    fn adopt() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 2,
            ..turn()
        };
        assert!(l.adopt(&other, |_| panic!()).is_err());
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 2,
            ..turn()
        };
        assert_eq!(l.discard(&other), 0);
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn latch() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 2,
            ..turn()
        };
        assert!(l.latch(&other, "two").is_err());
        assert_eq!(l.discard(&t), 1);
    }
}

mod fence_newer {
    use super::*;
    #[test]
    fn adopt() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 4,
            ..turn()
        };
        assert!(l.adopt(&other, |_| panic!()).is_err());
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn discard() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 4,
            ..turn()
        };
        assert_eq!(l.discard(&other), 0);
        assert_eq!(l.discard(&t), 1);
    }
    #[test]
    fn latch() {
        let mut l = LatchedSteers::default();
        let t = turn();
        l.latch(&t, "one").unwrap();
        let other = RunningTurn {
            generation: 4,
            ..turn()
        };
        assert!(l.latch(&other, "two").is_err());
        assert_eq!(l.discard(&t), 1);
    }
}

mod invalid_buffer {
    use super::*;
    #[test]
    fn epoch() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn { epoch: 0, ..turn() };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn negative() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn {
            epoch: -1,
            ..turn()
        };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn blank() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn {
            sid: "  ",
            ..turn()
        };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn empty() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn { sid: "", ..turn() };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn generation() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn {
            generation: 0,
            ..turn()
        };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn old() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn {
            generation: -1,
            ..turn()
        };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
    #[test]
    fn managed() {
        let mut l = LatchedSteers::default();
        let t = RunningTurn {
            managed: true,
            ..turn()
        };
        assert!(l.latch(&t, "msg").is_err());
        assert_eq!(l.discard(&t), 0);
    }
}

mod notes {
    use super::*;
    #[test]
    fn image() {
        let s = steer_media_text(" hi ", &file("/safe/file", "image/gif")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("vision_analyze"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn png() {
        let s = steer_media_text(" hi ", &file("/safe/file", "image/png")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("vision_analyze"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn jpeg() {
        let s = steer_media_text(" hi ", &file("/safe/file", "image/jpeg")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("vision_analyze"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn audio() {
        let s = steer_media_text(" hi ", &file("/safe/file", "audio/mpeg")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("transcription"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn wav() {
        let s = steer_media_text(" hi ", &file("/safe/file", "audio/wav")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("transcription"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn video() {
        let s = steer_media_text(" hi ", &file("/safe/file", "video/mp4")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("video analysis"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn webm() {
        let s = steer_media_text(" hi ", &file("/safe/file", "video/webm")).unwrap();
        assert!(s.contains("/safe/file"));
        assert!(s.contains("video analysis"));
        assert!(s.ends_with("\n\nhi"));
    }
    #[test]
    fn order() {
        let s=steer_media_text("",&json!({"media":[{"path":"/a"},{"path":"/b"},{"path":"/c"}],"media_types":["audio/wav","image/png","video/mp4"]})).unwrap();
        assert!(s.find("/b").unwrap() < s.find("/c").unwrap());
        assert!(s.find("/c").unwrap() < s.find("/a").unwrap());
    }
    #[test]
    fn caption() {
        assert!(!steer_media_text("  ", &file("/file", "image/png"))
            .unwrap()
            .ends_with("\n\n"));
    }
}

mod unsafe_path {
    use super::*;
    #[test]
    fn empty() {
        assert!(steer_media_text("a", &file("", "image/png")).is_err());
    }
    #[test]
    fn relative() {
        assert!(steer_media_text("a", &file("file", "image/png")).is_err());
    }
    #[test]
    fn parent() {
        assert!(steer_media_text("a", &file("/foo/../bar", "image/png")).is_err());
    }
    #[test]
    fn line() {
        assert!(steer_media_text("a", &file("/a\nb", "image/png")).is_err());
    }
    #[test]
    fn cr() {
        assert!(steer_media_text("a", &file("/a\rb", "image/png")).is_err());
    }
    #[test]
    fn tab() {
        assert!(steer_media_text("a", &file("/x\ty", "image/png")).is_err());
    }
    #[test]
    fn root() {
        assert!(steer_media_text("a", &file("/", "image/png")).is_err());
    }
    #[test]
    fn blank() {
        assert!(steer_media_text("a", &file("   ", "image/png")).is_err());
    }
}

mod mime {
    use super::*;
    #[test]
    fn empty() {
        assert!(steer_media_text("a", &file("/x", "")).is_err());
    }
    #[test]
    fn slash() {
        assert!(steer_media_text("a", &file("/x", "/")).is_err());
    }
    #[test]
    fn pdf() {
        assert!(steer_media_text("a", &file("/x", "application/pdf")).is_err());
    }
    #[test]
    fn text() {
        assert!(steer_media_text("a", &file("/x", "text/plain")).is_err());
    }
    #[test]
    fn missing() {
        assert!(steer_media_text("a", &file("/x", "audio")).is_err());
    }
    #[test]
    fn no_sub() {
        assert!(steer_media_text("a", &file("/x", "image/")).is_err());
    }
    #[test]
    fn unknown() {
        assert!(steer_media_text("a", &file("/x", "other/a")).is_err());
    }
    #[test]
    fn extra() {
        assert!(steer_media_text("a", &file("/x", "image/png/gif")).is_err());
    }
    #[test]
    fn upper() {
        assert!(steer_media_text("a", &file("/x", "IMAGE/PNG")).is_err());
    }
    #[test]
    fn space() {
        assert!(steer_media_text("a", &file("/x", "audio/m p3")).is_err());
    }
    #[test]
    fn colon() {
        assert!(steer_media_text("a", &file("/x", "video/mp4:")).is_err());
    }
    #[test]
    fn wildcard() {
        assert!(steer_media_text("a", &file("/x", "image/*")).is_err());
    }
}

mod malformed {
    use super::*;
    #[test]
    fn empty() {
        assert!(steer_media_text("a", &json!({})).is_err());
    }
    #[test]
    fn nil() {
        assert!(steer_media_text("a", &json!(null)).is_err());
    }
    #[test]
    fn list() {
        assert!(steer_media_text("a", &json!([])).is_err());
    }
    #[test]
    fn no_files() {
        assert!(steer_media_text("a", &json!({"media_types":["image/png"]})).is_err());
    }
    #[test]
    fn no_types() {
        assert!(steer_media_text("a", &json!({"media":[{"path":"/a"}]})).is_err());
    }
    #[test]
    fn unequal() {
        assert!(steer_media_text(
            "a",
            &json!({"media":[{"path":"/a"}],"media_types":["image/png","audio/wav"]})
        )
        .is_err());
    }
    #[test]
    fn invalid_path() {
        assert!(steer_media_text(
            "a",
            &json!({"media":[{"path":1}],"media_types":["image/png"]})
        )
        .is_err());
    }
    #[test]
    fn invalid_type() {
        assert!(
            steer_media_text("a", &json!({"media":[{"path":"/a"}],"media_types":[true]})).is_err()
        );
    }
    #[test]
    fn none() {
        assert!(steer_media_text("a", &json!({"media":[],"media_types":[]})).is_err());
    }
}
