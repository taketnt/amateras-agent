use amateras_agent::hermes_cli::web_routers::{
    _common::{credential_preview, is_preview, public_settings},
    delegation::{model_routes, profile_routes},
};
use serde_json::{json, Value};
fn row() -> Value {
    json!({"name":"brief","description":"Short","model":"small","provider":"local"})
}
fn form(row: Value) -> Value {
    json!({"options":[row]})
}
fn clean(row: Value) -> Result<Value, u16> {
    model_routes(&Value::Null, &form(row), &[]).map(|mut v| v["options"][0].take())
}
fn change(k: &str, v: Value) -> Result<Value, u16> {
    let mut r = row();
    r[k] = v;
    clean(r)
}
fn saved(old: Value, new: Value) -> Result<Value, u16> {
    model_routes(&form(old), &form(new), &[]).map(|mut v| v["options"][0].take())
}

mod validation {
    use super::*;
    #[test]
    fn minimal() {
        assert_eq!(clean(row()).unwrap(), row())
    }
    #[test]
    fn url() {
        let mut v = row();
        v["provider"] = Value::Null;
        v["base_url"] = " https://local.test ".into();
        assert_eq!(clean(v).unwrap()["base_url"], "https://local.test")
    }
    #[test]
    fn missing() {
        assert_eq!(model_routes(&Value::Null, &json!({}), &[]), Err(422))
    }
    #[test]
    fn array() {
        assert_eq!(
            model_routes(&Value::Null, &json!({"options":["x"]}), &[]),
            Err(422)
        )
    }
    #[test]
    fn empty() {
        assert_eq!(
            model_routes(&Value::Null, &json!({"options":[]}), &[]).unwrap(),
            json!({"options":[]})
        )
    }
    #[test]
    fn duplicate() {
        let mut r = row();
        r["name"] = " brief ".into();
        assert_eq!(
            model_routes(&Value::Null, &json!({"options":[row(),r]}), &[]),
            Err(400)
        )
    }
    #[test]
    fn known() {
        assert_eq!(
            model_routes(
                &Value::Null,
                &json!({"options":[row()],"default":" brief "}),
                &[]
            )
            .unwrap()["default"],
            "brief"
        )
    }
    #[test]
    fn unknown() {
        assert_eq!(
            model_routes(&Value::Null, &json!({"options":[row()],"default":"x"}), &[]),
            Err(400)
        )
    }
    #[test]
    fn name_blank() {
        assert_eq!(change("name", json!(" ")), Err(400))
    }
    #[test]
    fn name_invalid() {
        assert_eq!(change("name", json!(false)), Err(400))
    }
    #[test]
    fn name_trim() {
        assert_eq!(change("name", json!(" valid ")).unwrap()["name"], "valid")
    }
    #[test]
    fn model_blank() {
        assert_eq!(change("model", json!(" ")), Err(400))
    }
    #[test]
    fn model_invalid() {
        assert_eq!(change("model", json!(false)), Err(400))
    }
    #[test]
    fn model_trim() {
        assert_eq!(change("model", json!(" valid ")).unwrap()["model"], "valid")
    }
    #[test]
    fn description_blank() {
        assert_eq!(change("description", json!(" ")), Err(400))
    }
    #[test]
    fn description_invalid() {
        assert_eq!(change("description", json!(false)), Err(400))
    }
    #[test]
    fn description_trim() {
        assert_eq!(
            change("description", json!(" valid ")).unwrap()["description"],
            "valid"
        )
    }
    #[test]
    fn provider_blank() {
        assert_eq!(change("provider", json!(" ")), Err(400))
    }
    #[test]
    fn provider_invalid() {
        assert_eq!(change("provider", json!(false)), Err(400))
    }
    #[test]
    fn provider_trim() {
        assert_eq!(
            change("provider", json!(" valid ")).unwrap()["provider"],
            "valid"
        )
    }
}

mod options {
    use super::*;
    #[test]
    fn effort_minimal() {
        assert_eq!(
            change("reasoning_effort", json!(" minimal ")).unwrap()["reasoning_effort"],
            "minimal"
        )
    }
    #[test]
    fn effort_low() {
        assert_eq!(
            change("reasoning_effort", json!(" low ")).unwrap()["reasoning_effort"],
            "low"
        )
    }
    #[test]
    fn effort_medium() {
        assert_eq!(
            change("reasoning_effort", json!(" medium ")).unwrap()["reasoning_effort"],
            "medium"
        )
    }
    #[test]
    fn effort_high() {
        assert_eq!(
            change("reasoning_effort", json!(" high ")).unwrap()["reasoning_effort"],
            "high"
        )
    }
    #[test]
    fn effort_xhigh() {
        assert_eq!(
            change("reasoning_effort", json!(" xhigh ")).unwrap()["reasoning_effort"],
            "xhigh"
        )
    }
    #[test]
    fn effort_max() {
        assert_eq!(
            change("reasoning_effort", json!(" max ")).unwrap()["reasoning_effort"],
            "max"
        )
    }
    #[test]
    fn effort_ultra() {
        assert_eq!(
            change("reasoning_effort", json!(" ultra ")).unwrap()["reasoning_effort"],
            "ultra"
        )
    }
    #[test]
    fn effort_persistent() {
        assert_eq!(
            change("reasoning_effort", json!(" persistent ")).unwrap()["reasoning_effort"],
            "persistent"
        )
    }
    #[test]
    fn effort_none() {
        assert_eq!(
            change("reasoning_effort", json!(" none ")).unwrap()["reasoning_effort"],
            "none"
        )
    }
    #[test]
    fn effort_disabled() {
        assert_eq!(
            change("reasoning_effort", json!(" disabled ")).unwrap()["reasoning_effort"],
            "disabled"
        )
    }
    #[test]
    fn tier_fast() {
        assert_eq!(
            change("service_tier", json!("fast")).unwrap()["service_tier"],
            "fast"
        )
    }
    #[test]
    fn tier_priority() {
        assert_eq!(
            change("service_tier", json!("priority")).unwrap()["service_tier"],
            "priority"
        )
    }
    #[test]
    fn tier_ultra() {
        assert_eq!(
            change("service_tier", json!("ultra")).unwrap()["service_tier"],
            "ultra"
        )
    }
    #[test]
    fn tier_ultrafast() {
        assert_eq!(
            change("service_tier", json!("ultrafast")).unwrap()["service_tier"],
            "ultrafast"
        )
    }
    #[test]
    fn tier_normal() {
        assert_eq!(
            change("service_tier", json!("normal")).unwrap()["service_tier"],
            "normal"
        )
    }
    #[test]
    fn tier_off() {
        assert_eq!(
            change("service_tier", json!("off")).unwrap()["service_tier"],
            "off"
        )
    }
    #[test]
    fn tier_standard() {
        assert_eq!(
            change("service_tier", json!("standard")).unwrap()["service_tier"],
            "standard"
        )
    }
    #[test]
    fn reject_auto() {
        assert_eq!(change("service_tier", json!("auto")), Err(400))
    }
    #[test]
    fn reject_cold() {
        assert_eq!(change("service_tier", json!("cold")), Err(400))
    }
    #[test]
    fn reject_unknown() {
        assert_eq!(change("service_tier", json!("unknown")), Err(400))
    }
    #[test]
    fn effort_invalid() {
        assert_eq!(change("reasoning_effort", json!("unknown")), Err(400))
    }
    #[test]
    fn custom() {
        let mut r = row();
        r["custom"] = json!(false);
        assert_eq!(
            model_routes(&Value::Null, &form(r), &["custom"]).unwrap()["options"][0]["custom"],
            false
        )
    }
    #[test]
    fn injected() {
        assert_eq!(change("unknown", json!("new")).unwrap(), row())
    }
    #[test]
    fn retain() {
        let mut r = row();
        r["old"] = json!([1]);
        assert_eq!(saved(r.clone(), r.clone()).unwrap(), r)
    }
    #[test]
    fn drop_changed() {
        let mut r = row();
        r["old"] = 1.into();
        let mut next = r.clone();
        next["old"] = 2.into();
        assert_eq!(saved(r, next).unwrap(), row())
    }
    #[test]
    fn instructions() {
        let v = json!("follow");
        assert_eq!(
            change("instructions", v.clone()).unwrap()["instructions"],
            v
        )
    }
    #[test]
    fn profile() {
        let v = json!("work");
        assert_eq!(change("profile", v.clone()).unwrap()["profile"], v)
    }
    #[test]
    fn label() {
        let v = json!("x");
        assert_eq!(change("label", v.clone()).unwrap()["label"], v)
    }
    #[test]
    fn toolsets() {
        let v = json!(["web"]);
        assert_eq!(change("toolsets", v.clone()).unwrap()["toolsets"], v)
    }
    #[test]
    fn request_overrides() {
        let v = json!({"foo":"x"});
        assert_eq!(
            change("request_overrides", v.clone()).unwrap()["request_overrides"],
            v
        )
    }
    #[test]
    fn fallback_providers() {
        let v = json!([]);
        assert_eq!(
            change("fallback_providers", v.clone()).unwrap()["fallback_providers"],
            v
        )
    }
    #[test]
    fn api_mode() {
        let v = json!("chat");
        assert_eq!(change("api_mode", v.clone()).unwrap()["api_mode"], v)
    }
}

mod credentials {
    use super::*;
    #[test]
    fn short() {
        assert_eq!(credential_preview("short"), "«redacted:***»")
    }
    #[test]
    fn empty() {
        assert!(credential_preview("").is_null())
    }
    #[test]
    fn boundary() {
        assert_eq!(credential_preview("abcdefghijkl"), "«redacted:abcd...ijkl»")
    }
    #[test]
    fn strip() {
        assert_eq!(
            credential_preview("ab\ncd1234efgh"),
            "«redacted:abcd...efgh»"
        )
    }
    #[test]
    fn unicode() {
        assert_eq!(
            credential_preview("あいうえおかきくけこさし"),
            "«redacted:あいうえ...けこさし»"
        )
    }
    #[test]
    fn non_mask() {
        assert!(!is_preview("abc...def"))
    }
    #[test]
    fn nested() {
        let value = json!({"fallback_providers":[{"api_key":"hidden"}],"request_overrides":{"headers":{"Authorization":"hidden"}}});
        assert!(!public_settings(&value).to_string().contains("hidden"))
    }
    #[test]
    fn rotation() {
        let mut old = row();
        old["api_key"] = "current".into();
        let mut next = row();
        next["api_key"] = "«redacted:stale»".into();
        assert_eq!(saved(old, next).unwrap()["api_key"], "current")
    }
    #[test]
    fn new_route() {
        assert_eq!(change("api_key", json!("***")), Err(409))
    }
    #[test]
    fn new_value() {
        assert_eq!(change("api_key", json!(" new ")).unwrap()["api_key"], "new")
    }
    #[test]
    fn renamed() {
        let mut old = row();
        old["api_key"] = "test".into();
        let mut next = public_settings(&old);
        next["original_name"] = "brief".into();
        next["name"] = "renamed".into();
        let v = saved(old, next).unwrap();
        assert_eq!(v["api_key"], "test");
        assert!(v.get("original_name").is_none())
    }
    #[test]
    fn cleared() {
        let mut old = row();
        old["api_key"] = "test".into();
        assert_eq!(saved(old, row()).unwrap(), row())
    }
    #[test]
    fn fallback() {
        let mut old = row();
        old["fallback_providers"] = json!([{"provider":"local","api_key":"example"}]);
        assert_eq!(saved(old.clone(), public_settings(&old)).unwrap(), old)
    }
    #[test]
    fn changed_base_url() {
        let mut old = row();
        old["api_key"] = "test".into();
        let mut next = public_settings(&old);
        next["base_url"] = "other".into();
        assert_eq!(saved(old, next), Err(409))
    }
    #[test]
    fn changed_provider() {
        let mut old = row();
        old["api_key"] = "test".into();
        let mut next = public_settings(&old);
        next["provider"] = "other".into();
        assert_eq!(saved(old, next), Err(409))
    }
    #[test]
    fn mask_0() {
        assert!(is_preview("***"))
    }
    #[test]
    fn mask_1() {
        assert!(is_preview("abcd...efgh"))
    }
    #[test]
    fn mask_2() {
        assert!(is_preview("«redacted-secret»"))
    }
    #[test]
    fn mask_3() {
        assert!(is_preview("«redacted-vault-secret»"))
    }
    #[test]
    fn mask_4() {
        assert!(is_preview("«redacted:***»"))
    }
}

mod profiles {
    use super::*;
    #[test]
    fn empty() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert!(profile_routes(&known, &json!({"profiles":[]})).is_ok())
    }
    #[test]
    fn missing() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert_eq!(profile_routes(&known, &json!({})), Err(422))
    }
    #[test]
    fn unknown() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert_eq!(
            profile_routes(&known, &json!({"profiles":[{"name":"other"}]})),
            Err(400)
        )
    }
    #[test]
    fn duplicate() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert_eq!(
            profile_routes(
                &known,
                &json!({"profiles":[{"name":"work"},{"name":" work "}]})
            ),
            Err(400)
        )
    }
    #[test]
    fn invalid_default() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert_eq!(
            profile_routes(&known, &json!({"profiles":[],"default":"home"})),
            Err(400)
        )
    }
    #[test]
    fn filter() {
        let known = vec!["home".to_string(), "work".to_string()];
        assert_eq!(
            profile_routes(
                &known,
                &json!({"profiles":[{"name":" work ","description":"  ","api_key":"x"}]})
            )
            .unwrap(),
            json!({"profiles":[{"name":"work"}]})
        )
    }
    #[test]
    fn order() {
        let known = vec!["home".to_string(), "work".to_string()];
        let body = json!({"profiles":[{"name":"work"},{"name":"home","description":"Home"}],"default":"home"});
        assert_eq!(profile_routes(&known, &body).unwrap(), body)
    }
}
