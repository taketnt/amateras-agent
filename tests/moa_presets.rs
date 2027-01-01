use amateras_agent::hermes_cli::{moa_config::*, models::pick_silent_default_model};
use serde_json::{json, Value};
fn preset() -> Value {
    json!({"reference_models":[{"model":"one","provider":"source"}],"aggregator":{"model":"all","provider":"combine"}})
}
mod cadence {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(fanout(&json!("")), "user_turn")
    }
    #[test]
    fn null() {
        assert_eq!(fanout(&json!(null)), "user_turn")
    }
    #[test]
    fn turn() {
        assert_eq!(fanout(&json!("USER_TURN")), "user_turn")
    }
    #[test]
    fn each() {
        assert_eq!(fanout(&json!(" Per_iteration ")), "per_iteration")
    }
    #[test]
    fn one() {
        assert_eq!(fanout(&json!("every_n:1")), "per_iteration")
    }
    #[test]
    fn valid() {
        assert_eq!(fanout(&json!("every_n:3")), "every_n:3")
    }
    #[test]
    fn float() {
        assert_eq!(fanout(&json!("every_n:4.0")), "every_n:4")
    }
    #[test]
    fn zero() {
        assert_eq!(fanout(&json!("every_n:0")), "user_turn")
    }
    #[test]
    fn negative() {
        assert_eq!(fanout(&json!("every_n:-3")), "user_turn")
    }
    #[test]
    fn bad() {
        assert_eq!(fanout(&json!("every_n:x")), "user_turn")
    }
    #[test]
    fn missing() {
        assert_eq!(fanout(&json!("every_n")), "user_turn")
    }
    #[test]
    fn object() {
        assert_eq!(fanout(&json!({"mode":"every_n","n":7})), "every_n:7")
    }
    #[test]
    fn mapped_single() {
        assert_eq!(fanout(&json!({"mode":"every_n","n":1})), "per_iteration")
    }
    #[test]
    fn mapped_empty() {
        assert_eq!(fanout(&json!({"mode":"every_n"})), "user_turn")
    }
    #[test]
    fn mapped_other() {
        assert_eq!(fanout(&json!({"mode":"per_iteration"})), "per_iteration")
    }
    #[test]
    fn overflow() {
        assert_eq!(fanout(&json!("every_n:inf")), "user_turn")
    }
}

mod slots {
    use super::*;
    #[test]
    fn empty() {
        let mut v = preset();
        let slot = json!({});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn blank() {
        let mut v = preset();
        let slot = json!({"provider":" ","model":"x"});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn missing_model() {
        let mut v = preset();
        let slot = json!({"provider":"p"});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn missing_provider() {
        let mut v = preset();
        let slot = json!({"model":"m"});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn recursive() {
        let mut v = preset();
        let slot = json!({"provider":" MoA ","model":"m"});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn scalar() {
        let mut v = preset();
        let slot = json!(2);
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 2)
    }
    #[test]
    fn normal() {
        let mut v = preset();
        let slot = json!({"provider":"foo","model":"bar"});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 0)
    }
    #[test]
    fn disabled() {
        let mut v = preset();
        let slot = json!({"provider":"p","model":"m","enabled":false});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 0)
    }
    #[test]
    fn trim() {
        let mut v = preset();
        let slot = json!({"provider":" p ","model":" m "});
        v["reference_models"][0] = slot.clone();
        v["aggregator"] = slot;
        assert_eq!(validate_moa_payload(&v).len(), 0)
    }
}

mod effort {
    use super::*;
    #[test]
    fn off() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!(false);
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("none")
        )
    }
    #[test]
    fn disabled() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!("disabled");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("none")
        )
    }
    #[test]
    fn none() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!("none");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("none")
        )
    }
    #[test]
    fn unknown() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!("wild");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!(null)
        )
    }
    #[test]
    fn normal() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!(" HIGH ");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("high")
        )
    }
    #[test]
    fn low() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!("low");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("low")
        )
    }
    #[test]
    fn extended() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!("xhigh");
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("xhigh")
        )
    }
    #[test]
    fn ignored() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!(true);
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!(null)
        )
    }
    #[test]
    fn object() {
        let mut v = preset();
        v["reference_models"][0]["reasoning_effort"] = json!({"enabled":true,"effort":"max"});
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["reasoning_effort"],
            json!("max")
        )
    }
}

mod timeouts {
    use super::*;
    #[test]
    fn negative() {
        let mut v = preset();
        v["reference_timeout"] = json!(-1);
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(!validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn zero() {
        let mut v = preset();
        v["reference_timeout"] = json!(0);
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(!validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn missing() {
        let mut v = preset();
        v["reference_timeout"] = json!(null);
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn bad() {
        let mut v = preset();
        v["reference_timeout"] = json!("invalid");
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(!validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn boolean() {
        let mut v = preset();
        v["reference_timeout"] = json!(true);
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(!validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn seconds() {
        let mut v = preset();
        v["reference_timeout"] = json!(600);
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), Some(600.0));
        assert!(validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn long() {
        let mut v = preset();
        v["reference_timeout"] = json!("7200");
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), Some(7200.0));
        assert!(validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn decimal() {
        let mut v = preset();
        v["reference_timeout"] = json!("1.5");
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), Some(1.5));
        assert!(validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn nan() {
        let mut v = preset();
        v["reference_timeout"] = json!("NaN");
        let n = normalize_moa_config(&v);
        assert_eq!(n["reference_timeout"].as_f64(), None);
        assert!(!validate_moa_payload(&v).is_empty())
    }
}

mod presets {
    use super::*;
    #[test]
    fn invalid() {
        assert!(!validate_moa_payload(&Value::Null).is_empty())
    }
    #[test]
    fn missing() {
        assert_eq!(validate_moa_payload(&json!({})).len(), 2)
    }
    #[test]
    fn bad_map() {
        assert!(!validate_moa_payload(&json!({"presets":{"bad":42}})).is_empty())
    }
    #[test]
    fn whitespace() {
        assert!(!validate_moa_payload(&json!({"presets":{" x ":preset()}})).is_empty())
    }
    #[test]
    fn fallback() {
        let v = normalize_moa_config(&Value::Null);
        assert_eq!(v["default_preset"], "default");
        assert_eq!(v["reference_models"].as_array().unwrap().len(), 2);
        assert_eq!(v["privacy_filter"], "off")
    }
    #[test]
    fn legacy() {
        let v = normalize_moa_config(&preset());
        assert_eq!(v["presets"]["default"]["aggregator"], v["aggregator"])
    }
    #[test]
    fn disabled() {
        let mut v = preset();
        v["enabled"] = "off".into();
        assert_eq!(normalize_moa_config(&v)["enabled"], false)
    }
    #[test]
    fn policy() {
        for (p, want) in [(" SILENT ", "silent"), ("unknown", "loud")] {
            let mut v = preset();
            v["degraded_reference_policy"] = p.into();
            assert_eq!(normalize_moa_config(&v)["degraded_reference_policy"], want)
        }
    }
    #[test]
    fn privacy() {
        for (p, want) in [
            (json!(true), "full"),
            (json!("display"), "display"),
            (json!(false), "off"),
        ] {
            assert_eq!(
                normalize_moa_config(&json!({"privacy_filter":p}))["privacy_filter"],
                want
            )
        }
    }
    #[test]
    fn named() {
        let cfg =
            json!({"presets":{"a":preset(),"b":preset()},"default_preset":"b","active_preset":"a"});
        let v = normalize_moa_config(&cfg);
        assert_eq!(v["default_preset"], "b");
        assert_eq!(v["active_preset"], "a")
    }
    #[test]
    fn unknown() {
        let v = normalize_moa_config(&json!({"presets":{"a":preset()},"active_preset":"other"}));
        assert_eq!(v["active_preset"], "");
        assert_eq!(v["default_preset"], "a")
    }
    #[test]
    fn resolve() {
        let v = preset();
        assert!(resolve_moa_preset(&v, Some("unknown")).is_none());
        assert_eq!(
            resolve_moa_preset(&v, None).unwrap()["aggregator"],
            v["aggregator"]
        )
    }
    #[test]
    fn json_refs() {
        let mut v = preset();
        v["reference_models"] = v["reference_models"].to_string().into();
        assert_eq!(
            normalize_moa_config(&v)["reference_models"][0]["model"],
            "one"
        );
        assert!(!validate_moa_payload(&v).is_empty())
    }
    #[test]
    fn minimal() {
        let mut v = preset();
        v["aggregator"]["enabled"] = false.into();
        v["aggregator"]["token"] = "hidden".into();
        let n = normalize_moa_config(&v);
        assert!(n["aggregator"].get("enabled").is_none());
        assert!(!n.to_string().contains("hidden"))
    }
    #[test]
    fn repeat() {
        let n = normalize_moa_config(&preset());
        assert_eq!(normalize_moa_config(&n), n)
    }
    #[test]
    fn path() {
        for k in ORDERED_FLAT_PRESET_KEYS {
            assert!(is_preset_field_path(&["moa", "presets", "p", k]))
        }
    }
    #[test]
    fn deep() {
        assert!(is_preset_field_path(&[
            "moa",
            "presets",
            "p",
            "aggregator",
            "reasoning_effort"
        ]));
        assert!(!is_preset_field_path(&[
            "moa",
            "presets",
            "p",
            "aggregator",
            "other"
        ]))
    }
    #[test]
    fn paths() {
        for name in ["", " test", "test "] {
            assert!(!is_preset_field_path(&["moa", "presets", name, "enabled"]))
        }
        assert!(!is_preset_field_path(&[]))
    }
}

mod defaults {
    use super::*;
    #[test]
    fn empty() {
        let models: Vec<String> = serde_json::from_value(json!([])).unwrap();
        assert_eq!(pick_silent_default_model(&models, None), "")
    }
    #[test]
    fn preferred() {
        let models: Vec<String> = serde_json::from_value(json!(["a", "b"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, Some("b")), "b")
    }
    #[test]
    fn skip() {
        let models: Vec<String> =
            serde_json::from_value(json!(["anthropic/claude-opus-5", "b"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, None), "b")
    }
    #[test]
    fn fable() {
        let models: Vec<String> =
            serde_json::from_value(json!(["claude-fable-5", "sonnet"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, None), "sonnet")
    }
    #[test]
    fn all() {
        let models: Vec<String> =
            serde_json::from_value(json!(["claude-opus-5", "claude-fable-5"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, None), "claude-opus-5")
    }
    #[test]
    fn community() {
        let models: Vec<String> = serde_json::from_value(json!(["my-opus", "b"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, None), "my-opus")
    }
    #[test]
    fn missing() {
        let models: Vec<String> = serde_json::from_value(json!(["a", "b"])).unwrap();
        assert_eq!(pick_silent_default_model(&models, Some("other")), "a")
    }
}
