#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::gateway::session_results::{attach_result, captured_resolution};
fn capture(v: Value) -> CapturedResult {
    let db = database();
    original(&db);
    captured_resolution(&row(&db, "a"), v, &|s| s.replace("private", "filtered")).unwrap()
}
fn terminal() -> Value {
    json!({"admission_id":"a","status":"terminal","outcome":"completed"})
}
fn merge(saved: Option<Value>, shown: Option<Value>) -> Value {
    let mut v = terminal();
    attach_result(&mut v, saved, shown).unwrap();
    v
}

mod outcome_interrupted {
    use super::*;
    #[test]
    fn yes() {
        let r = capture(json!({"result":{"interrupted":true}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn one() {
        let r = capture(json!({"result":{"interrupted":1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn negative() {
        let r = capture(json!({"result":{"interrupted":-1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn text() {
        let r = capture(json!({"result":{"interrupted":"yes"}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn list() {
        let r = capture(json!({"result":{"interrupted":[1]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn object() {
        let r = capture(json!({"result":{"interrupted":{"key":false}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn no() {
        let r = capture(json!({"result":{"interrupted":false}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn zero() {
        let r = capture(json!({"result":{"interrupted":0}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn blank() {
        let r = capture(json!({"result":{"interrupted":""}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn none() {
        let r = capture(json!({"result":{"interrupted":null}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn empty() {
        let r = capture(json!({"result":{"interrupted":[]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn map() {
        let r = capture(json!({"result":{"interrupted":{}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
}

mod outcome_failed {
    use super::*;
    #[test]
    fn yes() {
        let r = capture(json!({"result":{"failed":true}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn one() {
        let r = capture(json!({"result":{"failed":1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn negative() {
        let r = capture(json!({"result":{"failed":-1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn text() {
        let r = capture(json!({"result":{"failed":"yes"}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn list() {
        let r = capture(json!({"result":{"failed":[1]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn object() {
        let r = capture(json!({"result":{"failed":{"key":false}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn no() {
        let r = capture(json!({"result":{"failed":false}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn zero() {
        let r = capture(json!({"result":{"failed":0}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn blank() {
        let r = capture(json!({"result":{"failed":""}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn none() {
        let r = capture(json!({"result":{"failed":null}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn empty() {
        let r = capture(json!({"result":{"failed":[]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn map() {
        let r = capture(json!({"result":{"failed":{}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
}

mod outcome_error {
    use super::*;
    #[test]
    fn yes() {
        let r = capture(json!({"result":{"error":true}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn one() {
        let r = capture(json!({"result":{"error":1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn negative() {
        let r = capture(json!({"result":{"error":-1}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn text() {
        let r = capture(json!({"result":{"error":"yes"}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn list() {
        let r = capture(json!({"result":{"error":[1]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn object() {
        let r = capture(json!({"result":{"error":{"key":false}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Failed));
    }
    #[test]
    fn no() {
        let r = capture(json!({"result":{"error":false}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn zero() {
        let r = capture(json!({"result":{"error":0}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn blank() {
        let r = capture(json!({"result":{"error":""}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn none() {
        let r = capture(json!({"result":{"error":null}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn empty() {
        let r = capture(json!({"result":{"error":[]}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
    #[test]
    fn map() {
        let r = capture(json!({"result":{"error":{}}}));
        assert!(matches!(r.outcome, CapturedOutcome::Completed));
    }
}

mod prepare {
    use super::*;
    #[test]
    fn priority() {
        let r = capture(json!({"result":{"error":"a","interrupted":true,"failed":true}}));
        assert!(matches!(r.outcome, CapturedOutcome::Interrupted));
    }
    #[test]
    fn failure() {
        let r = capture(json!({"result":{"error":"failed"}}));
        assert_eq!(r.result["result"]["completed"], false);
        assert_eq!(r.result["result"]["failed"], true);
    }
    #[test]
    fn interrupted() {
        let r = capture(json!({"result":{"interrupted":true}}));
        assert_eq!(r.result["result"]["completed"], false);
    }
    #[test]
    fn silent() {
        let r = capture(
            json!({"result":{"silenced":true,"final_response":"quiet","pre_transform_response":"hidden"}}),
        );
        assert_eq!(r.result["result"]["final_response"], "");
        assert!(r.result["result"]["pre_transform_response"].is_null());
    }
    #[test]
    fn tools() {
        let r = capture(json!({"result":{"tools":["secret"]}}));
        assert!(r.result["result"].get("tools").is_none());
    }
    #[test]
    fn tools_with_rows() {
        let r = capture(json!({"result":{"messages":[],"tools":["secret"]}}));
        assert!(r.result["result"].get("tools").is_none());
    }
    #[test]
    fn model() {
        let r = capture(json!({"result":{"model":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["model"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn finish() {
        let r = capture(json!({"result":{"finish_reason":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["finish_reason"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn answer() {
        let r = capture(json!({"result":{"final_response":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["final_response"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn trace() {
        let r = capture(json!({"result":{"trace_id":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["trace_id"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn error() {
        let r = capture(json!({"result":{"error":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["error"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn nested() {
        let r = capture(json!({"result":{"nested":["private",{"k":"private"}]}}));
        assert_eq!(
            r.result["result"]["nested"],
            json!(["filtered",{"k":"filtered"}])
        );
    }
    #[test]
    fn image() {
        let r = capture(json!({"result":{"value":"data:image/png;base64,private"}}));
        assert_eq!(r.result["result"]["value"], "data:image/png;base64,private");
    }
    #[test]
    fn audio() {
        let r = capture(json!({"result":{"value":"data:audio/wav;base64,private"}}));
        assert_eq!(r.result["result"]["value"], "data:audio/wav;base64,private");
    }
    #[test]
    fn video() {
        let r = capture(json!({"result":{"value":"data:video/mp4;base64,private"}}));
        assert_eq!(r.result["result"]["value"], "data:video/mp4;base64,private");
    }
    #[test]
    fn text() {
        let r = capture(json!({"result":{"value":"data:text/plain;base64,private"}}));
        assert_eq!(
            r.result["result"]["value"],
            "data:text/plain;base64,private"
        );
    }
    #[test]
    fn usage() {
        let r = capture(json!({"result":{},"usage":{"model":"private","input":12}}));
        assert_eq!(r.result["usage"], json!({"model":"filtered","input":12}));
    }
}

mod invalid_capture {
    use super::*;
    #[test]
    fn absent() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!({}), &str::to_owned).is_err());
    }
    #[test]
    fn flag() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!(true), &str::to_owned).is_err());
    }
    #[test]
    fn array() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!([]), &str::to_owned).is_err());
    }
    #[test]
    fn nil() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!(null), &str::to_owned).is_err());
    }
    #[test]
    fn number() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!(0), &str::to_owned).is_err());
    }
    #[test]
    fn empty() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!(""), &str::to_owned).is_err());
    }
    #[test]
    fn inner() {
        let db = database();
        original(&db);
        assert!(
            captured_resolution(&row(&db, "a"), json!({"result":null}), &str::to_owned).is_err()
        );
    }
    #[test]
    fn inner_array() {
        let db = database();
        original(&db);
        assert!(captured_resolution(&row(&db, "a"), json!({"result":[]}), &str::to_owned).is_err());
    }
    #[test]
    fn inner_text() {
        let db = database();
        original(&db);
        assert!(
            captured_resolution(&row(&db, "a"), json!({"result":"x"}), &str::to_owned).is_err()
        );
    }
    #[test]
    fn inner_flag() {
        let db = database();
        original(&db);
        assert!(
            captured_resolution(&row(&db, "a"), json!({"result":false}), &str::to_owned).is_err()
        );
    }
}

mod saved {
    use super::*;
    #[test]
    fn flag() {
        let data = json!(false);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn number() {
        let data = json!(0);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn negative() {
        let data = json!(-2);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn string() {
        let data = json!("reply");
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn map() {
        let data = json!({"model":"m"});
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn list() {
        let data = json!([1, 2]);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn nil() {
        let data = json!(null);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn unicode() {
        let data = json!("あ");
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn nested() {
        let data = json!({"messages":[{"role":"assistant","content":"reply"}]});
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(Some(full), Some(json!({"result":12345})));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
}

mod shown {
    use super::*;
    #[test]
    fn flag() {
        let data = json!(false);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn number() {
        let data = json!(0);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn negative() {
        let data = json!(-2);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn string() {
        let data = json!("reply");
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn map() {
        let data = json!({"model":"m"});
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn list() {
        let data = json!([1, 2]);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn nil() {
        let data = json!(null);
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn unicode() {
        let data = json!("あ");
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
    #[test]
    fn nested() {
        let data = json!({"messages":[{"role":"assistant","content":"reply"}]});
        let full = json!({"result":data,"usage":{"tokens":7},"internal":"hidden"});
        let r = merge(None, Some(full));
        assert_eq!(r["result"], data);
        assert_eq!(r["usage"]["tokens"], 7);
        assert!(r.get("internal").is_none());
    }
}

mod protect {
    use super::*;
    #[test]
    fn queued() {
        let mut r = json!({"status":"queued"});
        attach_result(
            &mut r,
            Some(json!({"result":"secret"})),
            Some(json!({"result":"hidden"})),
        )
        .unwrap();
        assert_eq!(r, json!({"status":"queued"}));
    }
    #[test]
    fn started() {
        let mut r = json!({"status":"started"});
        attach_result(
            &mut r,
            Some(json!({"result":"secret"})),
            Some(json!({"result":"hidden"})),
        )
        .unwrap();
        assert_eq!(r, json!({"status":"started"}));
    }
    #[test]
    fn unknown() {
        let mut r = json!({"status":"unknown"});
        attach_result(
            &mut r,
            Some(json!({"result":"secret"})),
            Some(json!({"result":"hidden"})),
        )
        .unwrap();
        assert_eq!(r, json!({"status":"unknown"}));
    }
    #[test]
    fn empty() {
        let mut r = json!({"status":""});
        attach_result(
            &mut r,
            Some(json!({"result":"secret"})),
            Some(json!({"result":"hidden"})),
        )
        .unwrap();
        assert_eq!(r, json!({"status":""}));
    }
    #[test]
    fn case_sensitive() {
        let mut r = json!({"status":"Terminal"});
        attach_result(
            &mut r,
            Some(json!({"result":"secret"})),
            Some(json!({"result":"hidden"})),
        )
        .unwrap();
        assert_eq!(r, json!({"status":"Terminal"}));
    }
    #[test]
    fn missing() {
        assert_eq!(merge(None, None), terminal());
    }
    #[test]
    fn empty_usage() {
        assert_eq!(merge(Some(json!({"result":{}})), None)["usage"], json!({}));
    }
    #[test]
    fn null_usage() {
        assert_eq!(
            merge(None, Some(json!({"result":{},"usage":null})))["usage"],
            json!({})
        );
    }
    #[test]
    fn omit_stored() {
        let r = merge(Some(json!({"result":{},"_stored":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitshown() {
        let r = merge(Some(json!({"result":{},"shown":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitprincipal_id() {
        let r = merge(Some(json!({"result":{},"principal_id":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitadmission_id() {
        let r = merge(Some(json!({"result":{},"admission_id":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitprivate() {
        let r = merge(Some(json!({"result":{},"private":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitrequest_id() {
        let r = merge(Some(json!({"result":{},"request_id":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitmessages() {
        let r = merge(Some(json!({"result":{},"messages":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitterminal_result() {
        let r = merge(Some(json!({"result":{},"terminal_result":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitpayload() {
        let r = merge(Some(json!({"result":{},"payload":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omitdata() {
        let r = merge(Some(json!({"result":{},"data":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
    #[test]
    fn omittrace() {
        let r = merge(Some(json!({"result":{},"trace":"secret"})), None);
        assert!(!r.to_string().contains("secret"));
    }
}

mod bad_storage {
    use super::*;
    #[test]
    fn missing() {
        let mut v = terminal();
        assert!(
            attach_result(&mut v, Some(json!({})), Some(json!({"result":"fallback"}))).is_err()
        );
        assert_eq!(v, terminal());
    }
    #[test]
    fn null_value() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!(null)),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn array() {
        let mut v = terminal();
        assert!(
            attach_result(&mut v, Some(json!([])), Some(json!({"result":"fallback"}))).is_err()
        );
        assert_eq!(v, terminal());
    }
    #[test]
    fn string() {
        let mut v = terminal();
        assert!(
            attach_result(&mut v, Some(json!("x")), Some(json!({"result":"fallback"}))).is_err()
        );
        assert_eq!(v, terminal());
    }
    #[test]
    fn flag() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!(false)),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn number() {
        let mut v = terminal();
        assert!(attach_result(&mut v, Some(json!(1)), Some(json!({"result":"fallback"}))).is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn usage_text() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!({"result":{},"usage":"x"})),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn usage_num() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!({"result":{},"usage":2})),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn usage_bool() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!({"result":{},"usage":false})),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
    #[test]
    fn usage_list() {
        let mut v = terminal();
        assert!(attach_result(
            &mut v,
            Some(json!({"result":{},"usage":[]})),
            Some(json!({"result":"fallback"}))
        )
        .is_err());
        assert_eq!(v, terminal());
    }
}
