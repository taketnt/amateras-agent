use amateras_agent::gateway::{
    session_detached_workers::expired_hold, session_input_cancel::CancelTarget,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn parse(v: Value) -> CancelTarget {
    CancelTarget::parse(&v).unwrap()
}
fn reject(v: Value) {
    assert_eq!(
        CancelTarget::parse(&v).unwrap_err().reason,
        "invalid_params"
    )
}
fn holds() -> BTreeMap<String, Value> {
    BTreeMap::from([(
        "job".into(),
        json!({"execution_id":"job","target_session_id":"s","admission_id":"a","generation":3,"check_deadline_at":9.5}),
    )])
}
fn check(h: &BTreeMap<String, Value>) -> bool {
    expired_hold(h, "s", "a", 3, 10.0).is_some()
}

mod conflict {
    use super::*;
    #[test]
    fn missing() {
        reject(json!({"session_id":"s"}));
    }
    #[test]
    fn nulls() {
        reject(
            json!({"session_id":"s","input_ids":null,"admission_ids":null,"input_id":null,"admission_id":null}),
        );
    }
    #[test]
    fn both() {
        reject(json!({"session_id":"s","input_id":"a","admission_id":"b"}));
    }
    #[test]
    fn empty() {
        reject(json!({"session_id":"s","input_ids":[]}));
    }
    #[test]
    fn none() {
        reject(json!({"session_id":"s","admission_ids":[]}));
    }
    #[test]
    fn neither() {
        reject(json!({"session_id":"s","input_ids":[],"admission_ids":[]}));
    }
    #[test]
    fn extra() {
        reject(json!({"session_id":"s","input_id":"a","principal_id":"x"}));
    }
    #[test]
    fn profile() {
        reject(json!({"session_id":"s","profile":"work","admission_id":"a"}));
    }
    #[test]
    fn mixed() {
        reject(json!({"session_id":"s","input_id":"x","admission_ids":["a"]}));
    }
    #[test]
    fn empty_mixed() {
        reject(json!({"session_id":"s","admission_id":"a","input_ids":[]}));
    }
    #[test]
    fn single_with_array() {
        reject(json!({"session_id":"s","input_id":"i","input_ids":["i"]}));
    }
    #[test]
    fn ticket_with_array() {
        reject(json!({"session_id":"s","admission_id":"a","admission_ids":["a"]}));
    }
}

mod input_id {
    use super::*;
    #[test]
    fn empty() {
        reject(json!({"session_id":"s","input_id":""}));
    }
    #[test]
    fn spaces() {
        reject(json!({"session_id":"s","input_id":"  "}));
    }
    #[test]
    fn tabs() {
        reject(json!({"session_id":"s","input_id":"\t"}));
    }
    #[test]
    fn wide() {
        reject(json!({"session_id":"s","input_id":"　"}));
    }
    #[test]
    fn number() {
        reject(json!({"session_id":"s","input_id":0}));
    }
    #[test]
    fn flag() {
        reject(json!({"session_id":"s","input_id":false}));
    }
    #[test]
    fn object() {
        reject(json!({"session_id":"s","input_id":{}}));
    }
    #[test]
    fn array() {
        reject(json!({"session_id":"s","input_id":[]}));
    }
}

mod input_ids {
    use super::*;
    #[test]
    fn empty() {
        reject(json!({"session_id":"s","input_ids":["i","","j"]}));
    }
    #[test]
    fn spaces() {
        reject(json!({"session_id":"s","input_ids":["i","  ","j"]}));
    }
    #[test]
    fn tabs() {
        reject(json!({"session_id":"s","input_ids":["i","\t","j"]}));
    }
    #[test]
    fn wide() {
        reject(json!({"session_id":"s","input_ids":["i","　","j"]}));
    }
    #[test]
    fn number() {
        reject(json!({"session_id":"s","input_ids":["i",0,"j"]}));
    }
    #[test]
    fn flag() {
        reject(json!({"session_id":"s","input_ids":["i",false,"j"]}));
    }
    #[test]
    fn object() {
        reject(json!({"session_id":"s","input_ids":["i",{},"j"]}));
    }
    #[test]
    fn array() {
        reject(json!({"session_id":"s","input_ids":["i",[],"j"]}));
    }
    #[test]
    fn nil() {
        reject(json!({"session_id":"s","input_ids":["i",null,"j"]}));
    }
    #[test]
    fn scalar() {
        reject(json!({"session_id":"s","input_ids":"abc"}));
    }
    #[test]
    fn map() {
        reject(json!({"session_id":"s","input_ids":{"id":"x"}}));
    }
    #[test]
    fn number_list() {
        reject(json!({"session_id":"s","input_ids":42}));
    }
}

mod valid_input_id {
    use super::*;
    #[test]
    fn simple() {
        let id = "x";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn japanese() {
        let id = "あ";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn exact() {
        let id = " 123 ";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn dash() {
        let id = "a-b";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn path() {
        let id = "a/b";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn numeric() {
        let id = "0";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn unicode() {
        let id = "🤖";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn case_sensitive() {
        let id = "A";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
    #[test]
    fn composed() {
        let id = "é";
        assert_eq!(
            parse(json!({"session_id":"s","input_id":id,"input_ids":null})),
            CancelTarget::Input(id.into())
        );
    }
}

mod admission_id {
    use super::*;
    #[test]
    fn empty() {
        reject(json!({"session_id":"s","admission_id":""}));
    }
    #[test]
    fn spaces() {
        reject(json!({"session_id":"s","admission_id":"  "}));
    }
    #[test]
    fn tabs() {
        reject(json!({"session_id":"s","admission_id":"\t"}));
    }
    #[test]
    fn wide() {
        reject(json!({"session_id":"s","admission_id":"　"}));
    }
    #[test]
    fn number() {
        reject(json!({"session_id":"s","admission_id":0}));
    }
    #[test]
    fn flag() {
        reject(json!({"session_id":"s","admission_id":false}));
    }
    #[test]
    fn object() {
        reject(json!({"session_id":"s","admission_id":{}}));
    }
    #[test]
    fn array() {
        reject(json!({"session_id":"s","admission_id":[]}));
    }
}

mod admission_ids {
    use super::*;
    #[test]
    fn empty() {
        reject(json!({"session_id":"s","admission_ids":["i","","j"]}));
    }
    #[test]
    fn spaces() {
        reject(json!({"session_id":"s","admission_ids":["i","  ","j"]}));
    }
    #[test]
    fn tabs() {
        reject(json!({"session_id":"s","admission_ids":["i","\t","j"]}));
    }
    #[test]
    fn wide() {
        reject(json!({"session_id":"s","admission_ids":["i","　","j"]}));
    }
    #[test]
    fn number() {
        reject(json!({"session_id":"s","admission_ids":["i",0,"j"]}));
    }
    #[test]
    fn flag() {
        reject(json!({"session_id":"s","admission_ids":["i",false,"j"]}));
    }
    #[test]
    fn object() {
        reject(json!({"session_id":"s","admission_ids":["i",{},"j"]}));
    }
    #[test]
    fn array() {
        reject(json!({"session_id":"s","admission_ids":["i",[],"j"]}));
    }
    #[test]
    fn nil() {
        reject(json!({"session_id":"s","admission_ids":["i",null,"j"]}));
    }
    #[test]
    fn scalar() {
        reject(json!({"session_id":"s","admission_ids":"abc"}));
    }
    #[test]
    fn map() {
        reject(json!({"session_id":"s","admission_ids":{"id":"x"}}));
    }
    #[test]
    fn number_list() {
        reject(json!({"session_id":"s","admission_ids":42}));
    }
}

mod valid_admission_id {
    use super::*;
    #[test]
    fn simple() {
        let id = "x";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn japanese() {
        let id = "あ";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn exact() {
        let id = " 123 ";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn dash() {
        let id = "a-b";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn path() {
        let id = "a/b";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn numeric() {
        let id = "0";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn unicode() {
        let id = "🤖";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn case_sensitive() {
        let id = "A";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
    #[test]
    fn composed() {
        let id = "é";
        assert_eq!(
            parse(json!({"session_id":"s","admission_id":id,"input_ids":null})),
            CancelTarget::Admission(id.into())
        );
    }
}

mod session_id {
    use super::*;
    #[test]
    fn empty() {
        reject(json!({"admission_id":"s","session_id":""}));
    }
    #[test]
    fn spaces() {
        reject(json!({"admission_id":"s","session_id":"  "}));
    }
    #[test]
    fn tabs() {
        reject(json!({"admission_id":"s","session_id":"\t"}));
    }
    #[test]
    fn wide() {
        reject(json!({"admission_id":"s","session_id":"　"}));
    }
    #[test]
    fn number() {
        reject(json!({"admission_id":"s","session_id":0}));
    }
    #[test]
    fn flag() {
        reject(json!({"admission_id":"s","session_id":false}));
    }
    #[test]
    fn object() {
        reject(json!({"admission_id":"s","session_id":{}}));
    }
    #[test]
    fn array() {
        reject(json!({"admission_id":"s","session_id":[]}));
    }
}

mod batch {
    use super::*;
    #[test]
    fn inputs() {
        let v = parse(json!({"session_id":"s","input_ids":["b","a","b"],"admission_ids":[]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec!["b".into(), "a".into()],
                admissions: vec![]
            }
        );
    }
    #[test]
    fn tickets() {
        let v = parse(json!({"session_id":"s","input_ids":[],"admission_ids":["b","a","b"]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec![],
                admissions: vec!["b".into(), "a".into()]
            }
        );
    }
    #[test]
    fn same() {
        let v = parse(json!({"session_id":"s","input_ids":["a"],"admission_ids":["a"]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec!["a".into()],
                admissions: vec!["a".into()]
            }
        );
    }
    #[test]
    fn both() {
        let v = parse(
            json!({"session_id":"s","input_ids":["x","y","x"],"admission_ids":["b","c","b"]}),
        );
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec!["x".into(), "y".into()],
                admissions: vec!["b".into(), "c".into()]
            }
        );
    }
    #[test]
    fn case_sensitive() {
        let v = parse(json!({"session_id":"s","input_ids":["a","A"],"admission_ids":["A","a"]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec!["a".into(), "A".into()],
                admissions: vec!["A".into(), "a".into()]
            }
        );
    }
    #[test]
    fn unicode() {
        let v = parse(json!({"session_id":"s","input_ids":["é","é"],"admission_ids":["あ","い"]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec!["é".into(), "é".into()],
                admissions: vec!["あ".into(), "い".into()]
            }
        );
    }
    #[test]
    fn exact() {
        let v =
            parse(json!({"session_id":"s","input_ids":[" x ","x"],"admission_ids":[" y ","y"]}));
        assert_eq!(
            v,
            CancelTarget::Batch {
                inputs: vec![" x ".into(), "x".into()],
                admissions: vec![" y ".into(), "y".into()]
            }
        );
    }
}

mod generation_hold {
    use super::*;
    #[test]
    fn zero() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(0);
        assert!(!check(&h));
    }
    #[test]
    fn old() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(2);
        assert!(!check(&h));
    }
    #[test]
    fn later() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(4);
        assert!(!check(&h));
    }
    #[test]
    fn negative() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(-1);
        assert!(!check(&h));
    }
    #[test]
    fn float() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(3.5);
        assert!(!check(&h));
    }
    #[test]
    fn string() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!("3");
        assert!(!check(&h));
    }
    #[test]
    fn nil() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(null);
        assert!(!check(&h));
    }
    #[test]
    fn flag() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!(true);
        assert!(!check(&h));
    }
    #[test]
    fn map() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!({});
        assert!(!check(&h));
    }
    #[test]
    fn list() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!([]);
        assert!(!check(&h));
    }
    #[test]
    fn empty() {
        let mut h = holds();
        h.get_mut("job").unwrap()["generation"] = json!("");
        assert!(!check(&h));
    }
}

mod check_deadline_at_hold {
    use super::*;
    #[test]
    fn later() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!(10.1);
        assert!(!check(&h));
    }
    #[test]
    fn negative() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!(-1);
        assert!(!check(&h));
    }
    #[test]
    fn string() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!("9.5");
        assert!(!check(&h));
    }
    #[test]
    fn nil() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!(null);
        assert!(!check(&h));
    }
    #[test]
    fn flag() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!(true);
        assert!(!check(&h));
    }
    #[test]
    fn map() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!({});
        assert!(!check(&h));
    }
    #[test]
    fn list() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!([]);
        assert!(!check(&h));
    }
    #[test]
    fn empty() {
        let mut h = holds();
        h.get_mut("job").unwrap()["check_deadline_at"] = json!("");
        assert!(!check(&h));
    }
}

mod target_session_id_hold {
    use super::*;
    #[test]
    fn different() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!("other");
        assert!(!check(&h));
    }
    #[test]
    fn case_sensitive() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!("S");
        assert!(!check(&h));
    }
    #[test]
    fn nil() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!(null);
        assert!(!check(&h));
    }
    #[test]
    fn flag() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!(true);
        assert!(!check(&h));
    }
    #[test]
    fn map() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!({});
        assert!(!check(&h));
    }
    #[test]
    fn list() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!([]);
        assert!(!check(&h));
    }
    #[test]
    fn empty() {
        let mut h = holds();
        h.get_mut("job").unwrap()["target_session_id"] = json!("");
        assert!(!check(&h));
    }
}

mod admission_id_hold {
    use super::*;
    #[test]
    fn different() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!("b");
        assert!(!check(&h));
    }
    #[test]
    fn case_sensitive() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!("A");
        assert!(!check(&h));
    }
    #[test]
    fn nil() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!(null);
        assert!(!check(&h));
    }
    #[test]
    fn flag() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!(true);
        assert!(!check(&h));
    }
    #[test]
    fn map() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!({});
        assert!(!check(&h));
    }
    #[test]
    fn list() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!([]);
        assert!(!check(&h));
    }
    #[test]
    fn empty() {
        let mut h = holds();
        h.get_mut("job").unwrap()["admission_id"] = json!("");
        assert!(!check(&h));
    }
}

mod execution_id_hold {
    use super::*;
    #[test]
    fn different() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!("unknown");
        assert!(!check(&h));
    }
    #[test]
    fn case_sensitive() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!("JOB");
        assert!(!check(&h));
    }
    #[test]
    fn nil() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!(null);
        assert!(!check(&h));
    }
    #[test]
    fn flag() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!(true);
        assert!(!check(&h));
    }
    #[test]
    fn map() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!({});
        assert!(!check(&h));
    }
    #[test]
    fn list() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!([]);
        assert!(!check(&h));
    }
    #[test]
    fn empty() {
        let mut h = holds();
        h.get_mut("job").unwrap()["execution_id"] = json!("");
        assert!(!check(&h));
    }
}

mod time {
    use super::*;
    #[test]
    fn before() {
        let h = holds();
        assert!(expired_hold(&h, "s", "a", 3, 9.499).is_none());
    }
    #[test]
    fn negative() {
        let h = holds();
        assert!(expired_hold(&h, "s", "a", 3, -1.0).is_none());
    }
    #[test]
    fn nan() {
        let h = holds();
        assert!(expired_hold(&h, "s", "a", 3, f64::NAN).is_none());
    }
    #[test]
    fn infinity() {
        let h = holds();
        assert!(expired_hold(&h, "s", "a", 3, f64::INFINITY).is_none());
    }
    #[test]
    fn neg_infinity() {
        let h = holds();
        assert!(expired_hold(&h, "s", "a", 3, f64::NEG_INFINITY).is_none());
    }
    #[test]
    fn exact() {
        let h = holds();
        assert_eq!(expired_hold(&h, "s", "a", 3, 9.5), Some(&h["job"]));
    }
    #[test]
    fn after() {
        let h = holds();
        assert!(check(&h));
    }
    #[test]
    fn absent() {
        let h = holds();
        assert!(!check(&BTreeMap::new()));
        assert!(check(&h));
    }
    #[test]
    fn duplicate() {
        let h = holds();
        let mut h = h;
        let mut v = h["job"].clone();
        v["execution_id"] = json!("job2");
        h.insert("job2".into(), v);
        assert!(!check(&h));
    }
    #[test]
    fn irrelevant() {
        let h = holds();
        let mut h = h;
        h.insert("job2".into(), json!({}));
        assert!(check(&h));
    }
}
