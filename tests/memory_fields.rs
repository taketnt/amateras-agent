use amateras_agent::hermes_cli::{web_routers::memory_providers::*, web_server_memory::*};
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn field(v: Value) -> Value {
    let mut v = v;
    v["key"] = "test_value".into();
    normalize_schema(&json!([v])).remove(0)
}

mod schema {
    use super::*;
    #[test]
    fn text() {
        let f = field(json!({}));
        assert_eq!(f["kind"], "text");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn hint_bool() {
        let f = field(json!({"type":"BOOL"}));
        assert_eq!(f["kind"], "boolean");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn boolean() {
        let f = field(json!({"default":false}));
        assert_eq!(f["kind"], "boolean");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn integer() {
        let f = field(json!({"default":0}));
        assert_eq!(f["kind"], "integer");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn int_hint() {
        let f = field(json!({"kind":"int"}));
        assert_eq!(f["kind"], "integer");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn number() {
        let f = field(json!({"default":1.5}));
        assert_eq!(f["kind"], "number");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn float_hint() {
        let f = field(json!({"type":"float"}));
        assert_eq!(f["kind"], "number");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn select() {
        let f = field(json!({"options":["a"]}));
        assert_eq!(f["kind"], "select");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn choices() {
        let f = field(json!({"choices":["a"],"default":true}));
        assert_eq!(f["kind"], "select");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn secret() {
        let f = field(json!({"secret":true,"choices":["a"]}));
        assert_eq!(f["kind"], "secret");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn explicit_secret() {
        let f = field(json!({"kind":"secret"}));
        assert_eq!(f["kind"], "secret");
        assert_eq!(f["label"], "Test Value")
    }
    #[test]
    fn unknown() {
        let f = field(json!({"kind":"unknown"}));
        assert_eq!(f["kind"], "text");
        assert_eq!(f["label"], "Test Value")
    }
}

mod boolean {
    use super::*;
    #[test]
    fn yes() {
        assert_eq!(
            json!(coerce_bool(&json!("yes"), true).unwrap()),
            json!(true)
        )
    }
    #[test]
    fn no() {
        assert_eq!(
            json!(coerce_bool(&json!("NO"), true).unwrap()),
            json!(false)
        )
    }
    #[test]
    fn on() {
        assert_eq!(json!(coerce_bool(&json!("on"), true).unwrap()), json!(true))
    }
    #[test]
    fn off() {
        assert_eq!(
            json!(coerce_bool(&json!("OFF"), true).unwrap()),
            json!(false)
        )
    }
    #[test]
    fn zero() {
        assert_eq!(json!(coerce_bool(&json!(0), true).unwrap()), json!(false))
    }
    #[test]
    fn nonzero() {
        assert_eq!(json!(coerce_bool(&json!(-1), true).unwrap()), json!(true))
    }
    #[test]
    fn empty() {
        assert_eq!(json!(coerce_bool(&json!(""), true).unwrap()), json!(true))
    }
    #[test]
    fn missing() {
        assert_eq!(json!(coerce_bool(&json!(null), true).unwrap()), json!(true))
    }
    #[test]
    fn native() {
        assert_eq!(json!(coerce_bool(&json!(true), true).unwrap()), json!(true))
    }
}

mod native {
    use super::*;
    #[test]
    fn whole() {
        let f = json!({"kind":"integer","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":5});
        assert_eq!(coerce_native(&f, &json!(" 12 ")).unwrap(), json!(12))
    }
    #[test]
    fn fraction() {
        let f = json!({"kind":"number","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":"yes"});
        assert_eq!(coerce_native(&f, &json!("1.5")).unwrap(), json!(1.5))
    }
    #[test]
    fn bool() {
        let f = json!({"kind":"boolean","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":true});
        assert_eq!(coerce_native(&f, &json!("off")).unwrap(), json!(false))
    }
    #[test]
    fn boolean_default() {
        let f = json!({"kind":"boolean","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":true});
        assert_eq!(coerce_native(&f, &json!(null)).unwrap(), json!(true))
    }
    #[test]
    fn integer_default() {
        let f = json!({"kind":"integer","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":5});
        assert_eq!(coerce_native(&f, &json!("")).unwrap(), json!(5))
    }
    #[test]
    fn text() {
        let f = json!({"kind":"text","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":"yes"});
        assert_eq!(coerce_native(&f, &json!(" hi ")).unwrap(), json!("hi"))
    }
    #[test]
    fn select() {
        let f = json!({"kind":"select","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":"yes"});
        assert_eq!(coerce_native(&f, &json!("yes")).unwrap(), json!("yes"))
    }
    #[test]
    fn select_empty() {
        let f = json!({"kind":"select","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":"yes"});
        assert_eq!(coerce_native(&f, &json!("")).unwrap(), json!("yes"))
    }
    #[test]
    fn text_default() {
        let f = json!({"kind":"text","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":"yes"});
        assert_eq!(coerce_native(&f, &json!("")).unwrap(), json!("yes"))
    }
    #[test]
    fn lower() {
        let f = json!({"kind":"integer","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":5});
        assert_eq!(coerce_native(&f, &json!(0)).unwrap(), json!(0))
    }
    #[test]
    fn upper() {
        let f = json!({"kind":"integer","options":[{"value":"yes"}],"minimum":0,"maximum":12,"default":5});
        assert_eq!(coerce_native(&f, &json!(12)).unwrap(), json!(12))
    }
}

mod invalid {
    use super::*;
    #[test]
    fn boolean() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"boolean","minimum":0,"maximum":10}),
                &json!("maybe")
            ),
            Err(400)
        )
    }
    #[test]
    fn array() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"boolean","minimum":0,"maximum":10}),
                &json!([])
            ),
            Err(400)
        )
    }
    #[test]
    fn object() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!({})
            ),
            Err(400)
        )
    }
    #[test]
    fn fraction() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"integer","minimum":0,"maximum":10}),
                &json!("2.2")
            ),
            Err(400)
        )
    }
    #[test]
    fn lower() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!(-1)
            ),
            Err(400)
        )
    }
    #[test]
    fn upper() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!(11)
            ),
            Err(400)
        )
    }
    #[test]
    fn inf() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!("inf")
            ),
            Err(400)
        )
    }
    #[test]
    fn nan() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!("NaN")
            ),
            Err(400)
        )
    }
    #[test]
    fn overflow() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"number","minimum":0,"maximum":10}),
                &json!("1e400")
            ),
            Err(400)
        )
    }
    #[test]
    fn numeric_bool() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"integer","minimum":0,"maximum":10}),
                &json!(true)
            ),
            Err(400)
        )
    }
    #[test]
    fn choice() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"select","minimum":0,"maximum":10}),
                &json!("other")
            ),
            Err(400)
        )
    }
    #[test]
    fn empty() {
        assert_eq!(
            coerce_native(
                &json!({"kind":"integer","minimum":0,"maximum":10}),
                &json!(null)
            ),
            Err(400)
        )
    }
}

mod declared {
    use super::*;
    #[test]
    fn map() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"json","options":[{"value":"a"}]}),
                &json!({"a":1})
            )
            .unwrap(),
            json!({"a":1})
        )
    }
    #[test]
    fn list() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"json","options":[{"value":"a"}]}),
                &json!("[1]")
            )
            .unwrap(),
            json!([1])
        )
    }
    #[test]
    fn decimal() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"number","options":[{"value":"a"}]}),
                &json!("1.5")
            )
            .unwrap(),
            json!(1.5)
        )
    }
    #[test]
    fn int() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"number","options":[{"value":"a"}]}),
                &json!("5.0")
            )
            .unwrap(),
            json!(5)
        )
    }
    #[test]
    fn blank() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"number","options":[{"value":"a"}]}),
                &json!("")
            )
            .unwrap(),
            json!(null)
        )
    }
    #[test]
    fn clear() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"json","options":[{"value":"a"}]}),
                &json!("  ")
            )
            .unwrap(),
            json!(null)
        )
    }
    #[test]
    fn string() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"text","options":[{"value":"a"}]}),
                &json!(" s ")
            )
            .unwrap(),
            json!("s")
        )
    }
    #[test]
    fn default_bool() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"bool","options":[{"value":"a"}]}),
                &json!("")
            )
            .unwrap(),
            json!(false)
        )
    }
    #[test]
    fn bool() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"bool","options":[{"value":"a"}]}),
                &json!("yes")
            )
            .unwrap(),
            json!(true)
        )
    }
    #[test]
    fn select() {
        assert_eq!(
            coerce_declared(
                &json!({"kind":"select","options":[{"value":"a"}]}),
                &json!("a")
            )
            .unwrap(),
            json!("a")
        )
    }
}

mod values {
    use super::*;
    #[test]
    fn merged() {
        let v = existing_values(
            "p",
            &json!({"k":2}),
            &json!({"k":3}),
            &json!({"memory":{"p":{"k":4},"provider_config":{"k":1,"extra":5}}}),
        );
        assert_eq!(v, json!({"k":4,"extra":5}))
    }
    #[test]
    fn holographic() {
        assert_eq!(
            existing_values(
                "holographic",
                &Value::Null,
                &json!({"k":0}),
                &json!({"plugins":{"hermes-memory-store":{"k":9}}})
            )["k"],
            9
        )
    }
    #[test]
    fn flat() {
        assert_eq!(
            existing_values("p", &json!({"k":1}), &json!({"k":2}), &Value::Null)["k"],
            2
        )
    }
    #[test]
    fn malformed() {
        assert_eq!(
            existing_values("p", &json!(1), &json!([]), &json!({})),
            json!({})
        )
    }
    #[test]
    fn empty() {
        assert!(normalize_schema(&json!([1,{},{"key":" "}])).is_empty())
    }
    #[test]
    fn label() {
        assert_eq!(title("my-new_plugin"), "My New Plugin")
    }
    #[test]
    fn secret() {
        assert_eq!(
            field_value(
                &field(json!({"secret":true})),
                &json!({"test_value":"hidden"}),
                &BTreeMap::new()
            )
            .unwrap(),
            ""
        )
    }
    #[test]
    fn env() {
        assert_eq!(
            field_value(
                &field(json!({"env_var":"SOURCE"})),
                &json!({}),
                &[("SOURCE".into(), "env".into())].into()
            )
            .unwrap(),
            "env"
        )
    }
    #[test]
    fn zero() {
        assert_eq!(
            field_value(
                &field(json!({"default":10})),
                &json!({"test_value":0}),
                &BTreeMap::new()
            )
            .unwrap(),
            "0"
        )
    }
    #[test]
    fn fallback() {
        assert_eq!(
            field_value(
                &field(json!({"default":"a","choices":["a"]})),
                &json!({"test_value":"x"}),
                &BTreeMap::new()
            )
            .unwrap(),
            "a"
        )
    }
    #[test]
    fn visibility() {
        let f = field(json!({"when":{"x":"a","y":"b"}}));
        assert!(!field_visible(&f, &json!({"x":"a"}), &BTreeMap::new(), &[]).unwrap());
        assert!(field_visible(&f, &json!({"x":"a","y":"b"}), &BTreeMap::new(), &[]).unwrap())
    }
    #[test]
    fn json_scalar() {
        for v in ["true", "2", "null", "broken"] {
            assert_eq!(
                coerce_declared(&json!({"kind":"json"}), &json!(v)),
                Err(400)
            )
        }
    }
    #[test]
    fn option() {
        let f = field(json!({"options":[{"label":"Choice","value":"a","description":"Help"}]}));
        assert_eq!(f["options"][0]["label"], "Choice");
        assert!(allowed(&f, "a"))
    }
}
