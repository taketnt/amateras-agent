#[path = "web_settings/mcp.rs"]
mod fixture;
#[path = "web_settings/request.rs"]
mod http;
use amateras_agent::hermes_cli::{
    mcp_config::ProbeFailure,
    web_routers::{_common::ProfileSettings, mcp::Servers},
};
use fixture::*;
use http::{get, put, request, Unavailable};
use serde_json::{json, Value};
const LIST: &str = "mcp/servers";
const DEMO: &str = "mcp/servers/demo";
const ENABLE: &str = "mcp/servers/demo/enabled";
const TOOLS: &str = "mcp/servers/demo/tools";
const TEST: &str = "mcp/servers/demo/test";
const LOGOUT: &str = "mcp/servers/demo/sign-out";
const PLUGIN: &str = "mcp/servers/portable";
fn host(f: &Factory) -> Servers<'_, Factory> {
    Servers {
        profiles: [("home".into(), f)].into(),
        default_profile: "home",
        writable: true,
    }
}
fn post(h: &Servers<'_, Factory>, path: &str, body: Value) -> Result<Value, u16> {
    request(h, "POST", path, None, body)
}
fn delete(h: &Servers<'_, Factory>, path: &str) -> Result<Value, u16> {
    request(h, "DELETE", path, None, Value::Null)
}
fn add() -> Value {
    json!({"name":"new","url":URL})
}

mod access {
    use super::*;
    #[test]
    fn get_list() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = get(&h, LIST).unwrap();
        assert_eq!(r["servers"][0]["transport"], "http");
        assert_eq!(r["servers"][0]["url"], URL)
    }
    #[test]
    fn missing() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(get(&h, "mcp/servers?profile=unknown"), Err(404))
    }
    #[test]
    fn scoped() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(
            request(
                &h,
                "GET",
                "mcp/servers?profile=other",
                Some("home"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn foreign() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut b = add();
        b["profile"] = json!("other");
        assert_eq!(request(&h, "POST", LIST, Some("home"), b), Err(403))
    }
    #[test]
    fn second() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let data = Data::new(json!({}));
        let other = Factory(data.clone());
        let mut h = h;
        h.profiles.insert("other".into(), &other);
        post(&h, "mcp/servers?profile=other", add()).unwrap();
        assert_eq!(data.saved.get(), 1);
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn scope_all() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(get(&h, "mcp/servers?profile=all"), Err(403))
    }
    #[test]
    fn offline() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.unavailable.set(true);
        assert_eq!(get(&h, LIST), Err(503));
        assert_eq!(Unavailable(503).load(), Err(503))
    }
    #[test]
    fn catalog() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.unavailable.set(true);
        assert_eq!(
            get(&h, "mcp/catalog"),
            Ok(json!({"entries":[],"diagnostics":[]}))
        )
    }
    #[test]
    fn gone() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, "mcp/catalog/install", Value::Null), Err(410))
    }
    #[test]
    fn config() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(get(&h, "config"), Err(403))
    }
    #[test]
    fn readonly_add() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(post(&h, LIST, add()), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn readonly_delete() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(delete(&h, DEMO), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn readonly_enable() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, ENABLE, json!({"enabled":true})), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn readonly_tools() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, TOOLS, json!({})), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn readonly_replace() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, LIST, json!({"servers":{}})), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn readonly_logout() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let mut h = h;
        h.writable = false;
        assert_eq!(post(&h, LOGOUT, Value::Null), Err(403));
        assert_eq!(d.saved.get(), 0)
    }
}

mod edits {
    use super::*;
    #[test]
    fn create() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = post(&h, LIST, add()).unwrap();
        assert_eq!(r["name"], "new");
        assert_eq!(r["enabled"], false);
        assert_eq!(d.saved.get(), 1)
    }
    #[test]
    fn local() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = post(
            &h,
            LIST,
            json!({"name":"local","command":"local","args":["--version"]}),
        )
        .unwrap();
        assert_eq!(r["transport"], "stdio");
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn duplicate() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, LIST, json!({"name":"demo","url":URL})), Err(409))
    }
    #[test]
    fn missing_name() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, LIST, json!({"url":URL})), Err(422))
    }
    #[test]
    fn no_target() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, LIST, json!({"name":"other"})), Err(400))
    }
    #[test]
    fn reject_token() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(
            post(
                &h,
                LIST,
                json!({"name":"other","url":URL,"bearer_token":"private"})
            ),
            Err(400)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn missing_key() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(
            post(&h, LIST, json!({"name":"other","url":URL,"auth":"header"})),
            Err(400)
        )
    }
    #[test]
    fn approved() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.key.set(true);
        delete(&h, DEMO).unwrap();
        let r = post(&h, LIST, json!({"name":"demo","url":URL,"auth":"header"})).unwrap();
        assert_eq!(r["auth"], "header");
        assert!(r.get("headers").is_none())
    }
    #[test]
    fn retarget() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.key.set(true);
        delete(&h, DEMO).unwrap();
        assert_eq!(
            post(
                &h,
                LIST,
                json!({"name":"demo","url":"https://elsewhere.example","auth":"header"})
            ),
            Err(400)
        )
    }
    #[test]
    fn conflict() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.conflict.set(true);
        assert_eq!(post(&h, LIST, add()), Err(409));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn denied() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("add");
        assert_eq!(post(&h, LIST, add()), Err(403))
    }
    #[test]
    fn locked() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.managed.set("mcp_servers.new");
        assert_eq!(post(&h, LIST, add()), Err(409))
    }
    #[test]
    fn remove() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(delete(&h, DEMO), Ok(json!({"ok":true})));
        assert_eq!(d.user.borrow()["other"], "keep");
        assert_eq!(get(&h, LIST).unwrap()["servers"], json!([]))
    }
    #[test]
    fn not_found() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(delete(&h, "mcp/servers/other"), Err(404))
    }
    #[test]
    fn remove_denied() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("remove");
        assert_eq!(delete(&h, DEMO), Err(403))
    }
    #[test]
    fn replace() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        put(&h, LIST, json!({"servers":{"new":{"url":URL}}})).unwrap();
        let doc = d.user.borrow();
        assert!(doc["mcp_servers"].get("demo").is_none());
        assert_eq!(doc["mcp_servers"]["new"]["enabled"], false)
    }
    #[test]
    fn omit() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(put(&h, LIST, json!({})), Err(422));
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn protected() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.user.borrow_mut()["mcp_servers"]["demo"]["headers"] = json!({"Authorization":"local"});
        assert_eq!(
            put(
                &h,
                LIST,
                json!({"servers":{"demo":{"url":"https://other.example","headers":{"Authorization":"local"}}}})
            ),
            Err(409)
        )
    }
}

mod overrides {
    use super::*;
    #[test]
    fn off() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = put(&h, ENABLE, json!({"enabled":false})).unwrap();
        assert_eq!(r, json!({"ok":true,"name":"demo","enabled":false}));
        assert_eq!(get(&h, LIST).unwrap()["servers"][0]["enabled"], false)
    }
    #[test]
    fn on() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.user.borrow_mut()["mcp_servers"]["demo"]["disabled"] = json!(true);
        put(&h, ENABLE, json!({"enabled":true})).unwrap();
        assert!(d.user.borrow()["mcp_servers"]["demo"]
            .get("disabled")
            .is_none())
    }
    #[test]
    fn missing() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(put(&h, ENABLE, json!({})), Err(422))
    }
    #[test]
    fn deny() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("disable");
        assert_eq!(put(&h, ENABLE, json!({"enabled":false})), Err(403))
    }
    #[test]
    fn conflict() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.conflict.set(true);
        assert_eq!(put(&h, TOOLS, json!({"include":[]})), Err(409))
    }
    #[test]
    fn unknown() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(put(&h, "mcp/servers/missing/tools", json!({})), Err(404))
    }
    #[test]
    fn include() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = put(
            &h,
            TOOLS,
            json!({"include":[" a ","a","b"],"exclude":["a"]}),
        )
        .unwrap();
        assert_eq!(r["tools"], json!({"include":["a","b"]}))
    }
    #[test]
    fn invalid() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(put(&h, TOOLS, json!({"include":[" "]})), Err(400))
    }
    #[test]
    fn clear() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        put(&h, TOOLS, json!({"exclude":["a"]})).unwrap();
        put(&h, TOOLS, json!({"exclude":[]})).unwrap();
        assert!(d.user.borrow()["mcp_servers"]["demo"]
            .get("tools")
            .is_none())
    }
    #[test]
    fn empty() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        put(&h, TOOLS, json!({"include":[]})).unwrap();
        assert_eq!(post(&h, TEST, Value::Null).unwrap()["tools"], json!([]))
    }
    #[test]
    fn locked() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.managed.set("mcp_servers.demo.tools");
        assert_eq!(put(&h, TOOLS, json!({"include":["x"]})), Err(409))
    }
}

mod plugins {
    use super::*;
    #[test]
    fn list() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        assert_eq!(
            get(&h, LIST).unwrap()["servers"][1]["description"],
            "Example plugin"
        )
    }
    #[test]
    fn reserved() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        assert_eq!(
            post(&h, LIST, json!({"name":"portable","url":URL})),
            Err(409)
        )
    }
    #[test]
    fn remove() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        assert_eq!(delete(&h, PLUGIN), Err(409))
    }
    #[test]
    fn replace() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        assert_eq!(
            put(&h, LIST, json!({"servers":{"portable":{"url":URL}}})),
            Err(400)
        )
    }
    #[test]
    fn keep() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        put(&h, LIST, json!({"servers":{}})).unwrap();
        assert_eq!(get(&h, LIST).unwrap()["servers"][0]["name"], "portable")
    }
    #[test]
    fn enabled() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        put(&h, &format!("{PLUGIN}/enabled"), json!({"enabled":false})).unwrap();
        let v = d.user.borrow();
        assert_eq!(v["plugins"]["mcp_tools"]["portable"]["enabled"], false);
        assert!(v["mcp_servers"].get("portable").is_none())
    }
    #[test]
    fn filters() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        put(
            &h,
            &format!("{PLUGIN}/tools"),
            json!({"exclude":["visible"]}),
        )
        .unwrap();
        let r = post(&h, &format!("{PLUGIN}/test"), Value::Null).unwrap();
        assert_eq!(r["tools"], json!([]))
    }
    #[test]
    fn preserve() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        put(&h, &format!("{PLUGIN}/enabled"), json!({"enabled":false})).unwrap();
        put(&h, &format!("{PLUGIN}/tools"), json!({"include":["a"]})).unwrap();
        assert_eq!(
            d.user.borrow()["plugins"]["mcp_tools"]["portable"],
            json!({"enabled":false,"include":["a"]})
        );
    }
    #[test]
    fn cleanup() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        for on in [false, true] {
            put(&h, &format!("{PLUGIN}/enabled"), json!({"enabled":on})).unwrap();
        }
        assert!(d.user.borrow().get("plugins").is_none())
    }
    #[test]
    fn locked() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.plugin();
        d.managed.set("plugins.mcp_tools");
        assert_eq!(put(&h, &format!("{PLUGIN}/tools"), json!({})), Err(409))
    }
}

mod discovery {
    use super::*;
    #[test]
    fn probe() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        let r = post(&h, TEST, Value::Null).unwrap();
        assert_eq!(
            r,
            json!({"ok":true,"tools":[{"name":"visible","schema_chars":14}],"prompts":4,"resources":2})
        );
        assert_eq!(d.probes.get(), 1)
    }
    #[test]
    fn cached() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.cached.set(true);
        assert_eq!(
            post(&h, TEST, Value::Null).unwrap()["tools"][0]["name"],
            "cached"
        );
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn refresh() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.cached.set(true);
        post(&h, &format!("{TEST}?refresh=true"), Value::Null).unwrap();
        assert_eq!(d.probes.get(), 1)
    }
    #[test]
    fn missing() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, "mcp/servers/missing/test", Value::Null), Err(404))
    }
    #[test]
    fn login() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.user.borrow_mut()["mcp_servers"]["demo"]["auth"] = json!("oauth");
        let r = post(&h, TEST, Value::Null).unwrap();
        assert_eq!(r["ok"], false);
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn logout() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.user.borrow_mut()["mcp_servers"]["demo"]["auth"] = json!("oauth");
        d.tokens.set(true);
        post(&h, LOGOUT, Value::Null).unwrap();
        assert!(!d.tokens.get());
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn no_auth() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        assert_eq!(post(&h, LOGOUT, Value::Null), Err(403))
    }
    #[test]
    fn read() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("get");
        assert_eq!(post(&h, TEST, Value::Null), Err(403));
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn list() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("list_tools");
        assert_eq!(post(&h, TEST, Value::Null), Err(403));
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn connect() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.deny.set("connect");
        assert_eq!(post(&h, TEST, Value::Null), Err(403));
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn timeout() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.failure.set(Some(ProbeFailure::Timeout));
        assert_eq!(
            post(&h, TEST, Value::Null),
            Ok(json!({"ok":false,"error":"connect_failed","tools":[]}))
        )
    }
    #[test]
    fn auth() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.failure.set(Some(ProbeFailure::Auth));
        assert_eq!(
            post(&h, TEST, Value::Null),
            Ok(json!({"ok":false,"error":"auth_required","tools":[]}))
        )
    }
    #[test]
    fn start() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.failure.set(Some(ProbeFailure::Start));
        assert_eq!(
            post(&h, TEST, Value::Null),
            Ok(json!({"ok":false,"error":"server_start_failed","tools":[]}))
        )
    }
    #[test]
    fn config() {
        let d = Data::example();
        let f = Factory(d.clone());
        let h = host(&f);
        d.failure.set(Some(ProbeFailure::Config));
        assert_eq!(
            post(&h, TEST, Value::Null),
            Ok(json!({"ok":false,"error":"config_invalid","tools":[]}))
        )
    }
}
