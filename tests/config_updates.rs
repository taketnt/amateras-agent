use amateras_agent::hermes_cli::web_server_config::*;
use serde_json::{json, Value};
struct Policy;
impl ConfigPolicy for Policy {
    fn writable(&self, path: &[&str], _: &Value) -> bool {
        !path.contains(&"deny")
    }
    fn locked(&self, path: &[&str]) -> bool {
        path.last() == Some(&"lock")
    }
}
fn merge(old: Value, patch: Value) -> Result<Value, u16> {
    merge_web_config(&old, &json!({}), &json!({"config":patch}), &Policy, false)
}
fn unset(path: Value) -> Result<Value, u16> {
    merge_web_config(
        &json!({"personalities":{"one":"uno","two":"dos"},"agent":{"personalities":{"a.b":"dotted","a":{"b":"keep"},"42":"integer","x\\y":"slash"}}}),
        &json!({}),
        &json!({"config":{},"unset":[path]}),
        &Policy,
        false,
    )
}

mod view {
    use super::*;
    #[test]
    fn string() {
        assert_eq!(
            config_for_web(&json!({"model":"a"}), None).unwrap(),
            json!({"model":"a","model_context_length":0})
        )
    }
    #[test]
    fn default_field() {
        assert_eq!(
            config_for_web(&json!({"model":{"default":"d"}}), None).unwrap(),
            json!({"model":"d","model_context_length":0})
        )
    }
    #[test]
    fn legacy() {
        assert_eq!(
            config_for_web(&json!({"model":{"name":"n"}}), None).unwrap(),
            json!({"model":"n","model_context_length":0})
        )
    }
    #[test]
    fn preferred() {
        assert_eq!(
            config_for_web(&json!({"model":{"name":"n","default":"d"}}), None).unwrap(),
            json!({"model":"d","model_context_length":0})
        )
    }
    #[test]
    fn empty() {
        assert_eq!(
            config_for_web(&json!({"model":{}}), None).unwrap(),
            json!({"model":"","model_context_length":0})
        )
    }
    #[test]
    fn length() {
        assert_eq!(
            config_for_web(
                &json!({"model":{"default":"m","context_length":8192}}),
                None
            )
            .unwrap(),
            json!({"model":"m","model_context_length":8192})
        )
    }
    #[test]
    fn negative() {
        assert_eq!(
            config_for_web(&json!({"model":{"context_length":-5}}), None).unwrap(),
            json!({"model":"","model_context_length":0})
        )
    }
    #[test]
    fn not_integer() {
        assert_eq!(
            config_for_web(&json!({"model":{"context_length":"100"}}), None).unwrap(),
            json!({"model":"","model_context_length":0})
        )
    }
    #[test]
    fn flag() {
        assert_eq!(
            config_for_web(&json!({"model":{"context_length":true}}), None).unwrap(),
            json!({"model":"","model_context_length":0})
        )
    }
    #[test]
    fn sparse() {
        assert_eq!(
            config_for_web(&json!({}), None),
            Ok(json!({"model_context_length":0}))
        )
    }
    #[test]
    fn defaults() {
        let v = config_for_web(
            &json!({"display":{"one":3}}),
            Some(&json!({"display":{"one":1,"two":2}})),
        )
        .unwrap();
        assert_eq!(v["display"], json!({"one":3,"two":2}))
    }
    #[test]
    fn private() {
        let v = config_for_web(
            &json!({"_internal":1,"display":{"_secret":"abc","x":2}}),
            None,
        )
        .unwrap();
        assert!(v.get("_internal").is_none());
        assert_eq!(v["display"], json!({"x":2}))
    }
    #[test]
    fn corrupt() {
        assert_eq!(config_for_web(&json!([]), None), Err(503))
    }
    #[test]
    fn model_metadata() {
        let v=config_for_web(&json!({"model":{"default":"id","api_key":"private","base_url":"https://hide.example"}}),None).unwrap();
        assert!(!v.to_string().contains("private"));
        assert!(!v.to_string().contains("hide.example"))
    }
    #[test]
    fn nested() {
        assert!(
            !config_for_web(&json!({"rows":[{"password":"hidden"}]}), None)
                .unwrap()
                .to_string()
                .contains("hidden")
        )
    }
    #[test]
    fn url() {
        assert!(
            !config_for_web(&json!({"url":"https://user:hidden@host"}), None)
                .unwrap()
                .to_string()
                .contains("hidden")
        )
    }
    #[test]
    fn query() {
        assert!(
            !config_for_web(&json!({"url":"https://host?key=hidden"}), None)
                .unwrap()
                .to_string()
                .contains("hidden")
        )
    }
    #[test]
    fn fragment() {
        assert!(!config_for_web(&json!({"url":"https://host#hidden"}), None)
            .unwrap()
            .to_string()
            .contains("hidden"))
    }
}

mod confidential {
    use super::*;
    #[test]
    fn protect_api_key() {
        let raw = json!({"section":{"apiKey":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"apiKey":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_auth() {
        let raw = json!({"section":{"auth":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"auth":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_authorization() {
        let raw = json!({"section":{"Authorization":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"Authorization":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_access_token() {
        let raw = json!({"section":{"access-token":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"access-token":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_refresh_token() {
        let raw = json!({"section":{"refresh_token":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"refresh_token":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_private_key() {
        let raw = json!({"section":{"privateKey":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"privateKey":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_client_secret() {
        let raw = json!({"section":{"client_secret":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"client_secret":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_headers() {
        let raw = json!({"section":{"headers":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"headers":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_extra_headers() {
        let raw = json!({"section":{"extraHeaders":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"extraHeaders":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_credentials() {
        let raw = json!({"section":{"credentials":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"credentials":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_environment() {
        let raw = json!({"section":{"environment":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"environment":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_cookies() {
        let raw = json!({"section":{"cookies":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"cookies":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_cookie() {
        let raw = json!({"section":{"cookie":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"cookie":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_password() {
        let raw = json!({"section":{"password":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"password":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_secret() {
        let raw = json!({"section":{"secret":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"secret":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_token() {
        let raw = json!({"section":{"token":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"token":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_x_api_key() {
        let raw = json!({"section":{"X_API_KEY":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"X_API_KEY":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_example_token() {
        let raw = json!({"section":{"EXAMPLE_TOKEN":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"EXAMPLE_TOKEN":"changed"}})),
            Err(403)
        )
    }
    #[test]
    fn protect_env() {
        let raw = json!({"section":{"env":"hidden"}});
        let view = config_for_web(&raw, None).unwrap();
        assert!(!view.to_string().contains("hidden"));
        assert_eq!(merge(raw.clone(), view), Ok(raw));
        assert_eq!(
            merge(json!({}), json!({"section":{"env":"changed"}})),
            Err(403)
        )
    }
}

mod context {
    use super::*;
    #[test]
    fn str() {
        assert_eq!(
            merge(json!({"model":"m"}), json!({"model_context_length":"123"})),
            Ok(json!({"model":{"default":"m","context_length":123}}))
        )
    }
    #[test]
    fn number() {
        assert_eq!(
            merge(json!({"model":"m"}), json!({"model_context_length":123})),
            Ok(json!({"model":{"default":"m","context_length":123}}))
        )
    }
    #[test]
    fn padded() {
        assert_eq!(
            merge(
                json!({"model":"m"}),
                json!({"model_context_length":" 123 "})
            ),
            Ok(json!({"model":{"default":"m","context_length":123}}))
        )
    }
    #[test]
    fn negative() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":-1})),
            Err(400)
        )
    }
    #[test]
    fn decimal() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":1.5})),
            Err(400)
        )
    }
    #[test]
    fn flag() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":true})),
            Err(400)
        )
    }
    #[test]
    fn missing() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":null})),
            Err(400)
        )
    }
    #[test]
    fn text() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":"bad"})),
            Err(400)
        )
    }
    #[test]
    fn object() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":{}})),
            Err(400)
        )
    }
    #[test]
    fn list() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":[1]})),
            Err(400)
        )
    }
    #[test]
    fn keep_route() {
        let old =
            json!({"model":{"context_length":1,"base_url":"https://here","api_key":"hidden"}});
        assert_eq!(
            merge(old, json!({"model_context_length":2})).unwrap()["model"],
            json!({"context_length":2,"base_url":"https://here","api_key":"hidden"})
        )
    }
    #[test]
    fn auto() {
        assert_eq!(
            merge(
                json!({"model":{"default":"a","context_length":22}}),
                json!({"model_context_length":0})
            )
            .unwrap()["model"],
            json!({"default":"a"})
        )
    }
    #[test]
    fn omitted() {
        let old = json!({"model":{"context_length":9}});
        assert_eq!(merge(old.clone(), json!({})), Ok(old))
    }
    #[test]
    fn absent() {
        assert_eq!(
            merge(json!({}), json!({"model_context_length":10})).unwrap()["model"]["default"],
            ""
        )
    }
    #[test]
    fn legacy() {
        assert_eq!(
            merge(json!({"model":"a"}), json!({"model_context_length":0})),
            Ok(json!({"model":"a"}))
        )
    }
}

mod deletions {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(unset(json!([])), Err(422))
    }
    #[test]
    fn root() {
        assert_eq!(unset(json!(["agent"])), Err(422))
    }
    #[test]
    fn wrong() {
        assert_eq!(unset(json!(["x", "test"])), Err(422))
    }
    #[test]
    fn section() {
        assert_eq!(unset(json!(["agent", "personalities"])), Err(422))
    }
    #[test]
    fn deeper() {
        assert_eq!(unset(json!(["agent", "personalities", "a", "b"])), Err(422))
    }
    #[test]
    fn blank() {
        assert_eq!(unset(json!(["personalities", " "])), Err(422))
    }
    #[test]
    fn number() {
        assert_eq!(unset(json!(["personalities", 42])), Err(422))
    }
    #[test]
    fn object() {
        assert_eq!(unset(json!({})), Err(422))
    }
    #[test]
    fn literal() {
        let v = unset(json!(["agent", "personalities", "a.b"])).unwrap();
        let p = &v["agent"]["personalities"];
        assert!(p.get("a.b").is_none());
        assert_eq!(p["a"]["b"], "keep")
    }
    #[test]
    fn slash() {
        assert!(
            unset(json!(["agent", "personalities", "x\\y"])).unwrap()["agent"]["personalities"]
                .get("x\\y")
                .is_none()
        )
    }
    #[test]
    fn numeric() {
        assert!(
            unset(json!(["agent", "personalities", "42"])).unwrap()["agent"]["personalities"]
                .get("42")
                .is_none()
        )
    }
    #[test]
    fn legacy() {
        assert_eq!(
            unset(json!(["personalities", "one"])).unwrap()["personalities"],
            json!({"two":"dos"})
        )
    }
    #[test]
    fn missing() {
        assert!(unset(json!(["personalities", "missing"])).is_ok())
    }
    #[test]
    fn locked() {
        assert_eq!(unset(json!(["personalities", "lock"])), Err(409))
    }
    #[test]
    fn denied() {
        assert_eq!(unset(json!(["personalities", "deny"])), Err(403))
    }
    #[test]
    fn recreate() {
        let cfg = json!({"personalities":{"one":{"old":1}}});
        let b =
            json!({"unset":[["personalities","one"]],"config":{"personalities":{"one":{"new":1}}}});
        assert_eq!(
            merge_web_config(&cfg, &json!({}), &b, &Policy, false).unwrap()["personalities"]["one"],
            json!({"new":1})
        )
    }
}

mod patch {
    use super::*;
    #[test]
    fn model() {
        assert_eq!(merge(json!({}), json!({"model":"new"})), Err(409))
    }
    #[test]
    fn providers() {
        assert_eq!(merge(json!({}), json!({"providers":"new"})), Err(409))
    }
    #[test]
    fn custom() {
        assert_eq!(
            merge(json!({}), json!({"custom_providers":"new"})),
            Err(409)
        )
    }
    #[test]
    fn aux() {
        assert_eq!(merge(json!({}), json!({"auxiliary":"new"})), Err(409))
    }
    #[test]
    fn delegate() {
        assert_eq!(merge(json!({}), json!({"delegation":"new"})), Err(409))
    }
    #[test]
    fn fallback() {
        assert_eq!(merge(json!({}), json!({"fallback_model":"new"})), Err(409))
    }
    #[test]
    fn fallbacks() {
        assert_eq!(
            merge(json!({}), json!({"fallback_providers":"new"})),
            Err(409)
        )
    }
    #[test]
    fn denied() {
        assert_eq!(merge(json!({}), json!({"deny":1})), Err(403))
    }
    #[test]
    fn locked() {
        assert_eq!(merge(json!({}), json!({"lock":1})), Err(409))
    }
    #[test]
    fn parent() {
        assert_eq!(merge(json!({}), json!({"lock":{"x":3}})), Err(409))
    }
    #[test]
    fn internal() {
        assert_eq!(merge(json!({}), json!({"_flag":1})), Err(403))
    }
    #[test]
    fn blank() {
        assert_eq!(merge(json!({}), json!({" ":4})), Err(403))
    }
    #[test]
    fn mask() {
        assert_eq!(merge(json!({}), json!({"k":"***"})), Err(400))
    }
    #[test]
    fn masked_item() {
        assert_eq!(merge(json!({}), json!({"k":["***"]})), Err(400))
    }
    #[test]
    fn rows() {
        assert_eq!(merge(json!({}), json!({"k":[{}]})), Err(400))
    }
    #[test]
    fn bad() {
        assert_eq!(merge(json!({}), json!([])), Err(422))
    }
    #[test]
    fn merge_nested_fields() {
        assert_eq!(
            merge(json!({"display":{"x":1,"y":2}}), json!({"display":{"x":3}})),
            Ok(json!({"display":{"x":3,"y":2}}))
        )
    }
    #[test]
    fn replace_list() {
        assert_eq!(
            merge(json!({"x":["a","b"]}), json!({"x":["c"]})),
            Ok(json!({"x":["c"]}))
        )
    }
    #[test]
    fn meta() {
        assert_eq!(
            merge(json!({}), json!({"_model_meta":"drop"})),
            Ok(json!({}))
        )
    }
    #[test]
    fn subtree() {
        assert_eq!(
            merge(json!({"x":{"token":"hide"}}), json!({"x":null})),
            Err(400)
        )
    }
    #[test]
    fn protected_list() {
        assert_eq!(
            merge(json!({"x":[{"token":"hide"}]}), json!({"x":[]})),
            Err(400)
        )
    }
    #[test]
    fn type_change() {
        assert_eq!(merge(json!({"x":4}), json!({"x":{"k":1}})), Err(400))
    }
    #[test]
    fn corrupt() {
        assert_eq!(merge(json!(true), json!({})), Err(503))
    }
    #[test]
    fn language() {
        let d = json!({"display":{"language":"en"}});
        let b = json!({"config":d});
        assert_eq!(merge_web_config(&json!({}), &d, &b, &Policy, true), Ok(d))
    }
    #[test]
    fn ordinary() {
        let d = json!({"display":{"language":"en"}});
        let b = json!({"config":d});
        assert_eq!(
            merge_web_config(&json!({}), &d, &b, &Policy, false),
            Ok(json!({}))
        )
    }
    #[test]
    fn reset() {
        let d = json!({"display":{"language":"en"}});
        let b = json!({"config":d});
        assert_eq!(
            merge_web_config(
                &json!({"display":{"language":"ja"}}),
                &d,
                &b,
                &Policy,
                false
            ),
            Ok(json!({"display":{}}))
        )
    }
}
