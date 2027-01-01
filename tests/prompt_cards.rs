#[path = "transfer/prompts.rs"]
pub mod fixture;
use fixture::*;

mod approval {
    use super::*;
    #[test]
    fn event() {
        let mut t = controls();
        let v = card(&mut t);
        let e = t.take_events();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0]["type"], "approval.request");
        assert_eq!(e[0]["payload"], v);
    }
    #[test]
    fn snapshot() {
        let mut t = controls();
        let v = card(&mut t);
        let r = t.snapshot(13.0, |_| true).unwrap();
        assert_eq!(r[0]["prompt_id"], v["prompt_id"]);
        assert_eq!(r[0]["remaining_s"].as_f64(), Some(7.0));
    }
    #[test]
    fn kind() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["kind"], json!("approval"));
    }
    #[test]
    fn command() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["command"], json!("run"));
    }
    #[test]
    fn prompt_id() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["prompt_id"], json!("a"));
    }
    #[test]
    fn choices() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["choices"], json!(["once", "deny", "session", "always"]));
    }
    #[test]
    fn timeout_s() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["timeout_s"].as_f64(), Some(10.0));
    }
    #[test]
    fn created_at() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["created_at"].as_f64(), Some(10.0));
    }
    #[test]
    fn deadline_at() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["deadline_at"].as_f64(), Some(20.0));
    }
    #[test]
    fn execution_generation() {
        let mut t = controls();
        let v = card(&mut t);
        assert_eq!(v["execution_generation"], json!(3));
    }
}

mod clarification {
    use super::*;
    #[test]
    fn event() {
        let mut t = controls();
        let v = question(&mut t);
        let e = t.take_events();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0]["type"], "clarify.request");
        assert_eq!(e[0]["payload"], v);
    }
    #[test]
    fn snapshot() {
        let mut t = controls();
        let v = question(&mut t);
        let r = t.snapshot(13.0, |_| true).unwrap();
        assert_eq!(r[0]["prompt_id"], v["prompt_id"]);
        assert_eq!(r[0]["remaining_s"].as_f64(), Some(12.0));
    }
    #[test]
    fn kind() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["kind"], json!("clarify"));
    }
    #[test]
    fn question_text() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["question"], json!("which?"));
    }
    #[test]
    fn multi_select() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["multi_select"], json!(false));
    }
    #[test]
    fn prompt_id() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["prompt_id"], json!("q"));
    }
    #[test]
    fn choices() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["choices"], json!(["yes", "no"]));
    }
    #[test]
    fn timeout_s() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["timeout_s"].as_f64(), Some(15.0));
    }
    #[test]
    fn created_at() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["created_at"].as_f64(), Some(10.0));
    }
    #[test]
    fn deadline_at() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["deadline_at"].as_f64(), Some(25.0));
    }
    #[test]
    fn execution_generation() {
        let mut t = controls();
        let v = question(&mut t);
        assert_eq!(v["execution_generation"], json!(3));
    }
}

mod policy {
    use super::*;
    #[test]
    fn allow_allow() {
        let mut t = controls();
        let p = approve(&mut t, json!({"allow_session":true,"allow_permanent":true})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "session", "always"]));
    }
    #[test]
    fn allow_deny() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":true,"allow_permanent":false}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "session"]));
    }
    #[test]
    fn allow_unset() {
        let mut t = controls();
        let p = approve(&mut t, json!({"allow_session":true,"allow_permanent":null})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "session"]));
    }
    #[test]
    fn allow_string() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":true,"allow_permanent":"yes"}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "session"]));
    }
    #[test]
    fn deny_allow() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":false,"allow_permanent":true}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "always"]));
    }
    #[test]
    fn deny_deny() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":false,"allow_permanent":false}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn deny_unset() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":false,"allow_permanent":null}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn deny_string() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":false,"allow_permanent":"yes"}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn unset_allow() {
        let mut t = controls();
        let p = approve(&mut t, json!({"allow_session":null,"allow_permanent":true})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "always"]));
    }
    #[test]
    fn unset_deny() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":null,"allow_permanent":false}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn unset_unset() {
        let mut t = controls();
        let p = approve(&mut t, json!({"allow_session":null,"allow_permanent":null})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn unset_string() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":null,"allow_permanent":"yes"}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn string_allow() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":"yes","allow_permanent":true}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny", "always"]));
    }
    #[test]
    fn string_deny() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":"yes","allow_permanent":false}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn string_unset() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":"yes","allow_permanent":null}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn string_string() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_session":"yes","allow_permanent":"yes"}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn edit() {
        let mut t = controls();
        let p = approve(&mut t, json!({"edit":{}})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn null_edit() {
        let mut t = controls();
        let p = approve(&mut t, json!({"edit":null})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn smart() {
        let mut t = controls();
        let p = approve(&mut t, json!({"smart_denied":true})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn malformed() {
        let mut t = controls();
        let p = approve(&mut t, json!({"smart_denied":"yes"})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn nil() {
        let mut t = controls();
        let p = approve(&mut t, json!({"smart_denied":null})).unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn neither() {
        let mut t = controls();
        let p = approve(
            &mut t,
            json!({"allow_permanent":false,"allow_session":false}),
        )
        .unwrap();
        assert_eq!(p["choices"], json!(["once", "deny"]));
    }
    #[test]
    fn optional() {
        let mut t = controls();
        assert_eq!(jobs(&mut t)["optional"], true);
    }
    #[test]
    fn no_session() {
        let mut t = controls();
        assert!(
            approve(&mut t, json!({"kind":"schedule","allow_session":false}))
                .unwrap()
                .get("optional")
                .is_none()
        );
    }
    #[test]
    fn explicit() {
        let mut t = controls();
        assert_eq!(
            approve(&mut t, json!({"optional":true})).unwrap()["optional"],
            true
        );
    }
    #[test]
    fn omitted() {
        let mut t = controls();
        assert!(card(&mut t).get("optional").is_none());
    }
}

mod redaction {
    use super::*;
    #[test]
    fn command() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","command":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["command"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn description() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","description":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["description"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn why() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","why":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["why"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn runs_on() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","runs_on":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["runs_on"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn boundary() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","boundary":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["boundary"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn effect() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","effect":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["effect"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn file_diff() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","file_diff":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["file_diff"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn edit() {
        let mut t = controls();
        let v = t
            .register(
                &json!({"request_id":"a","edit":"private"}),
                None,
                0.0,
                |_| json!("masked"),
            )
            .unwrap();
        assert_eq!(v["edit"], "masked");
        assert!(!t.take_events()[0].to_string().contains("private"));
    }
    #[test]
    fn jobs() {
        let mut t = controls();
        let v=t.register(&json!({"request_id":"a","jobs":[{"index":2,"name":"private","summary":"private","secret":99}]}),None,0.0,|_|json!("masked")).unwrap();
        assert_eq!(
            v["jobs"],
            json!([{"index":2,"name":"masked","summary":"masked"}])
        );
    }
    #[test]
    fn choices() {
        let mut t = controls();
        let v = t
            .register_clarify(
                &json!({"clarify_id":"q","question":"private","choices":["private"]}),
                None,
                0.0,
                |_| "masked".into(),
            )
            .unwrap();
        assert!(!v["choices"].to_string().contains("private"));
    }
    #[test]
    fn question() {
        let mut t = controls();
        let v = t
            .register_clarify(
                &json!({"clarify_id":"q","question":"private","choices":["private"]}),
                None,
                0.0,
                |_| "masked".into(),
            )
            .unwrap();
        assert!(!v["question"].to_string().contains("private"));
    }
    #[test]
    fn session_key() {
        let mut t = controls();
        let v = approve(&mut t, json!({"session_key":"secret"})).unwrap();
        assert!(v.get("session_key").is_none());
    }
    #[test]
    fn private() {
        let mut t = controls();
        let v = approve(&mut t, json!({"private":"secret"})).unwrap();
        assert!(v.get("private").is_none());
    }
    #[test]
    fn route() {
        let mut t = controls();
        let v = approve(&mut t, json!({"route":"secret"})).unwrap();
        assert!(v.get("route").is_none());
    }
    #[test]
    fn principal_id() {
        let mut t = controls();
        let v = approve(&mut t, json!({"principal_id":"secret"})).unwrap();
        assert!(v.get("principal_id").is_none());
    }
    #[test]
    fn transport() {
        let mut t = controls();
        let v = approve(&mut t, json!({"transport":"secret"})).unwrap();
        assert!(v.get("transport").is_none());
    }
    #[test]
    fn token() {
        let mut t = controls();
        let v = approve(&mut t, json!({"token":"secret"})).unwrap();
        assert!(v.get("token").is_none());
    }
    #[test]
    fn payload() {
        let mut t = controls();
        let v = approve(&mut t, json!({"payload":"secret"})).unwrap();
        assert!(v.get("payload").is_none());
    }
}

mod invalid_card {
    use super::*;
    #[test]
    fn empty() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"request_id":""})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn missing() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"request_id":null})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn wrong() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"request_id":5})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn blank() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"request_id":"　"})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn jobs_null() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":null})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn jobs_object() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":{}})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn jobs_string() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":"x"})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn jobs_array() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[[]]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn zero() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":0}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn negative() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":-1}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn fraction() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":1.5}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn bool_index() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":true}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn string_index() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":"1"}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
    #[test]
    fn duplicate() {
        let mut t = controls();
        assert!(approve(&mut t, json!({"jobs":[{"index":2},{"index":2}]})).is_err());
        assert!(t.take_events().is_empty());
        card(&mut t);
    }
}

mod invalid_question {
    use super::*;
    #[test]
    fn empty() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["question"] = json!("");
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn blank() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["question"] = json!(" ");
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn nil() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["question"] = json!(null);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn missing() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["clarify_id"] = json!(null);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn bool_id() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["clarify_id"] = json!(false);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn flag() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["multi_select"] = json!(1);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn multi() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["multi_select"] = json!("yes");
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn choice() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!("yes");
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn map() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!({});
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn empty_choice() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!([""]);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn nil_choice() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!([null]);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn mixed() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!(["ok", 2]);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
    #[test]
    fn boolean() {
        let mut t = controls();
        let mut p = json!({"clarify_id":"q","question":"?"});
        p["choices"] = json!(true);
        assert!(t.register_clarify(&p, None, 0.0, str::to_owned).is_err());
        assert!(t.take_events().is_empty());
        question(&mut t);
    }
}

mod clock {
    use super::*;
    #[test]
    fn zero() {
        let mut t = controls();
        assert!(t
            .register(&json!({"request_id":"a"}), Some(0.0), 0.0, Value::clone)
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn negative() {
        let mut t = controls();
        assert!(t
            .register(&json!({"request_id":"a"}), Some(-1.0), 0.0, Value::clone)
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn infinite() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(f64::INFINITY),
                0.0,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn nan() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(f64::NAN),
                0.0,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn past() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(f64::NEG_INFINITY),
                0.0,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn bad_now() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(1.0),
                f64::NAN,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn infinite_now() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(1.0),
                f64::INFINITY,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn overflow() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(f64::MAX),
                f64::MAX,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn resolution() {
        let mut t = controls();
        assert!(t
            .register(
                &json!({"request_id":"a"}),
                Some(0.1),
                f64::MAX,
                Value::clone
            )
            .is_err());
        assert!(t.take_events().is_empty());
    }
}

mod poll {
    use super::*;
    #[test]
    fn before() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert_eq!(t.waiting_kinds(19.99, |_| true).unwrap().len(), 2);
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(19.99, |_| true).unwrap().len(), 2);
        assert_eq!(t.take_events().len(), 0);
    }
    #[test]
    fn exact() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert_eq!(t.waiting_kinds(20.00, |_| true).unwrap().len(), 1);
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(20.00, |_| true).unwrap().len(), 1);
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn between() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert_eq!(t.waiting_kinds(23.00, |_| true).unwrap().len(), 1);
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(23.00, |_| true).unwrap().len(), 1);
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn last() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert_eq!(t.waiting_kinds(25.00, |_| true).unwrap().len(), 0);
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(25.00, |_| true).unwrap().len(), 0);
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn later() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert_eq!(t.waiting_kinds(100.00, |_| true).unwrap().len(), 0);
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(100.00, |_| true).unwrap().len(), 0);
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn inactive() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert!(t.waiting_kinds(11.0, |_| false).unwrap().is_empty());
        assert!(t.take_events().is_empty());
        assert_eq!(t.snapshot(11.0, |_| true).unwrap().len(), 2);
    }
    #[test]
    fn invalid() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert!(t.waiting_kinds(f64::NAN, |_| true).is_err());
        assert!(t.take_events().is_empty());
    }
    #[test]
    fn single() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        assert!(t
            .waiting_kinds(11.0, |id| id == "q")
            .unwrap()
            .contains("clarify"));
    }
    #[test]
    fn prune() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        t.snapshot(11.0, |id| id == "a").unwrap();
        assert_eq!(t.take_events()[0]["type"], "clarify.settled");
    }
    #[test]
    fn once() {
        let mut t = controls();
        card(&mut t);
        question(&mut t);
        t.take_events();
        t.snapshot(26.0, |_| true).unwrap();
        t.snapshot(27.0, |_| true).unwrap();
        assert_eq!(t.take_events().len(), 2);
    }
}

mod generation {
    use super::*;
    #[test]
    fn old() {
        let mut t = controls();
        card(&mut t);
        assert!(t.advance(2).is_err());
        assert_eq!(t.generation(), 3);
    }
    #[test]
    fn same() {
        let mut t = controls();
        card(&mut t);
        assert!(t.advance(3).is_err());
        assert_eq!(t.snapshot(11.0, |_| true).unwrap().len(), 1);
    }
    #[test]
    fn advance() {
        let mut t = controls();
        card(&mut t);
        t.advance(4).unwrap();
        assert_eq!(t.take_events()[1]["payload"]["execution_generation"], 3);
    }
    #[test]
    fn again() {
        let mut t = controls();
        card(&mut t);
        t.advance(4).unwrap();
        assert_eq!(card(&mut t)["execution_generation"], 4);
    }
    #[test]
    fn reused() {
        let mut t = controls();
        card(&mut t);
        assert!(approve(&mut t, json!({})).is_err());
    }
    #[test]
    fn reserved() {
        let mut t = controls();
        card(&mut t);
        t.note_restored("q");
        assert!(t
            .register_clarify(
                &json!({"clarify_id":"q","question":"?"}),
                None,
                0.0,
                str::to_owned
            )
            .is_err());
    }
    #[test]
    fn old_restore() {
        let mut t = controls();
        card(&mut t);
        t.note_restored("q");
        t.settle_restored(2, None);
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn settle_once() {
        let mut t = controls();
        card(&mut t);
        t.note_restored("q");
        t.settle_restored(3, None);
        t.note_restored("q");
        t.settle_restored(3, None);
        assert_eq!(t.take_events().len(), 2);
    }
    #[test]
    fn still_live() {
        let mut t = controls();
        card(&mut t);
        t.note_restored("a");
        t.settle_restored(3, None);
        assert_eq!(t.take_events().len(), 1);
    }
    #[test]
    fn restored() {
        let mut t = controls();
        card(&mut t);
        t.note_restored("b");
        t.note_restored("c");
        t.settle_restored(3, Some("b"));
        assert_eq!(t.take_events()[1]["payload"]["prompt_id"], "b");
    }
}
