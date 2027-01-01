#[path = "web_settings/mcp.rs"]
mod support;
use amateras_agent::hermes_cli::{
    web_routers::mcp::{replace_servers, ServerFactory, ServerHost},
    web_server_mcp::{checked_server, ServerSnapshot},
};
use serde_json::{json, Value};
use support::*;
fn checked(raw: Value) -> Result<Value, u16> {
    checked_server("demo", &raw, |_| false)
}

mod invalid {
    use super::*;
    #[test]
    fn blank() {
        assert_eq!(checked_server("", &json!({"url":URL}), |_| true), Err(400))
    }
    #[test]
    fn space() {
        assert_eq!(
            checked_server("a b", &json!({"url":URL}), |_| true),
            Err(400)
        )
    }
    #[test]
    fn slash() {
        assert_eq!(
            checked_server("a/b", &json!({"url":URL}), |_| true),
            Err(400)
        )
    }
    #[test]
    fn unicode() {
        assert_eq!(
            checked_server("日本", &json!({"url":URL}), |_| true),
            Err(400)
        )
    }
    #[test]
    fn control() {
        assert_eq!(
            checked_server("a\nb", &json!({"url":URL}), |_| true),
            Err(400)
        )
    }
    #[test]
    fn too_long() {
        assert_eq!(checked_server("sssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssss",&json!({"url":URL}),|_|true),Err(400))
    }
    #[test]
    fn missing() {
        assert_eq!(checked(json!({})), Err(400))
    }
    #[test]
    fn list() {
        assert_eq!(checked(json!([])), Err(400))
    }
    #[test]
    fn null() {
        assert_eq!(checked(json!(null)), Err(400))
    }
    #[test]
    fn string() {
        assert_eq!(checked(json!("test")), Err(400))
    }
    #[test]
    fn both() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","command":"local"})),
            Err(400)
        )
    }
    #[test]
    fn auth() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","auth":"unknown"})),
            Err(400)
        )
    }
    #[test]
    fn raw_token() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","bearer_token":"hidden"})),
            Err(400)
        )
    }
    #[test]
    fn header() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","headers":{"Authorization":"hidden"}})),
            Err(400)
        )
    }
    #[test]
    fn extra_header() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","headers":{"X-Key":"hidden"}})),
            Err(400)
        )
    }
    #[test]
    fn no_local_key() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","auth":"header"})),
            Err(400)
        )
    }
    #[test]
    fn credentials() {
        assert_eq!(
            checked(json!({"url":"https://person:pass@demo.example"})),
            Err(400)
        )
    }
    #[test]
    fn query() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp?secret=1"})),
            Err(400)
        )
    }
    #[test]
    fn fragment() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp#token"})),
            Err(400)
        )
    }
    #[test]
    fn scheme() {
        assert_eq!(checked(json!({"url":"file:///test"})), Err(400))
    }
    #[test]
    fn whitespace() {
        assert_eq!(checked(json!({"url":"https://a b/"})), Err(400))
    }
    #[test]
    fn invalid_port() {
        assert_eq!(checked(json!({"url":"https://host:0"})), Err(400))
    }
    #[test]
    fn http_args() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","args":["x"]})),
            Err(400)
        )
    }
    #[test]
    fn http_env() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","env":{"A":"v"}})),
            Err(400)
        )
    }
    #[test]
    fn timeout() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","timeout":0})),
            Err(400)
        )
    }
    #[test]
    fn connect_timeout() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","connect_timeout":-1})),
            Err(400)
        )
    }
    #[test]
    fn string_timeout() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","timeout":"3"})),
            Err(400)
        )
    }
    #[test]
    fn enable() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","enabled":1})),
            Err(400)
        )
    }
    #[test]
    fn disable() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","disabled":"yes"})),
            Err(400)
        )
    }
    #[test]
    fn ambiguous() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","enabled":true,"disabled":false})),
            Err(400)
        )
    }
    #[test]
    fn filter_type() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":"all"})),
            Err(400)
        )
    }
    #[test]
    fn empty_tool() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":{"include":[""]}})),
            Err(400)
        )
    }
    #[test]
    fn tool_key() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":{"other":true}})),
            Err(400)
        )
    }
    #[test]
    fn unknown() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","other":1})),
            Err(400)
        )
    }
    #[test]
    fn arguments() {
        assert_eq!(checked(json!({"command":"local","args":[false]})), Err(400))
    }
    #[test]
    fn env_shape() {
        assert_eq!(checked(json!({"command":"local","env":[]})), Err(400))
    }
    #[test]
    fn env_value() {
        assert_eq!(checked(json!({"command":"local","env":{"A":1}})), Err(400))
    }
    #[test]
    fn env_literal() {
        assert_eq!(
            checked(json!({"command":"local","env":{"A":"literal"}})),
            Err(400)
        )
    }
    #[test]
    fn stdio_auth() {
        assert_eq!(checked(json!({"command":"local","auth":"oauth"})), Err(400))
    }
    #[test]
    fn blank_command() {
        assert_eq!(checked(json!({"command":" "})), Err(400))
    }
    #[test]
    fn invalid_key() {
        assert_eq!(
            checked(json!({"command":"local","env":{"A-B":"${X}"}})),
            Err(400)
        )
    }
}

mod entries {
    use super::*;
    #[test]
    fn default_state() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp"})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false}))
        )
    }
    #[test]
    fn enabled() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","enabled":true})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":true}))
        )
    }
    #[test]
    fn disabled() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","disabled":true})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false}))
        )
    }
    #[test]
    fn negative_flag() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","disabled":false})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":true}))
        )
    }
    #[test]
    fn timeout() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","timeout":1.5})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false,"timeout":1.5}))
        )
    }
    #[test]
    fn connect() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","connect_timeout":10})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false,"connect_timeout":10}))
        )
    }
    #[test]
    fn oauth() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","auth":"oauth"})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false,"auth":"oauth"}))
        )
    }
    #[test]
    fn tools() {
        assert_eq!(
            checked(
                json!({"url":"https://demo.example/mcp","tools":{"include":["one"," one ","two"]}})
            ),
            Ok(
                json!({"url":"https://demo.example/mcp","enabled":false,"tools":{"include":["one","two"]}})
            )
        )
    }
    #[test]
    fn all_off() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":{"include":[]}})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false,"tools":{"include":[]}}))
        )
    }
    #[test]
    fn exclude() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":{"exclude":["one","one"]}})),
            Ok(
                json!({"url":"https://demo.example/mcp","enabled":false,"tools":{"exclude":["one"]}})
            )
        )
    }
    #[test]
    fn prefer_include() {
        assert_eq!(
            checked(
                json!({"url":"https://demo.example/mcp","tools":{"include":["one"],"exclude":["two"]}})
            ),
            Ok(
                json!({"url":"https://demo.example/mcp","enabled":false,"tools":{"include":["one"]}})
            )
        )
    }
    #[test]
    fn empty_exclude() {
        assert_eq!(
            checked(json!({"url":"https://demo.example/mcp","tools":{"exclude":[]}})),
            Ok(json!({"url":"https://demo.example/mcp","enabled":false}))
        )
    }
    #[test]
    fn stdio() {
        assert_eq!(
            checked(json!({"command":"local","args":["--version"]})),
            Ok(json!({"enabled":false,"command":"local","args":["--version"]}))
        )
    }
    #[test]
    fn env() {
        let v = checked(json!({"command":"local","env":{"A":"${VALUE}"}})).unwrap();
        assert_eq!(v["env"]["A"], "${VALUE}")
    }
    #[test]
    fn reference() {
        let v = checked_server("demo", &json!({"url":URL,"auth":"header"}), |k| {
            k == "MCP_DEMO_API_KEY"
        })
        .unwrap();
        assert_eq!(v["headers"]["Authorization"], "Bearer ${MCP_DEMO_API_KEY}")
    }
    #[test]
    fn round_trip() {
        let v = checked_server("demo", &json!({"url":URL,"auth":"header"}), |_| true).unwrap();
        assert_eq!(checked_server("demo", &v, |_| true), Ok(v))
    }
}

mod snapshots {
    use super::*;
    #[test]
    fn list() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        let v = h.snapshot().unwrap().list(&h).unwrap();
        assert_eq!(v["servers"][0]["name"], "demo");
        assert_eq!(v["servers"][0]["source"], "config")
    }
    #[test]
    fn plugins() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.plugin();
        let v = h.snapshot().unwrap().list(&h).unwrap();
        let row = &v["servers"][1];
        assert_eq!(row["description"], "Example plugin");
        assert_eq!(row["plugin"], "extension");
        assert_eq!(row["source"], "plugin")
    }
    #[test]
    fn deny() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.deny.set("get");
        assert_eq!(h.snapshot().unwrap().list(&h), Ok(json!({"servers":[]})))
    }
    #[test]
    fn shadow() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.plugin();
        d.user.borrow_mut()["mcp_servers"]["portable"] = json!({"command":"local"});
        let v = h.snapshot().unwrap().list(&h).unwrap();
        assert_eq!(v["servers"][1]["source"], "config")
    }
    #[test]
    fn invalid() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        assert_eq!(ServerSnapshot::from_config(json!(true)).list(&h), Err(503))
    }
    #[test]
    fn section() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        assert_eq!(
            ServerSnapshot::from_config(json!({"mcp_servers":"bad"})).list(&h),
            Err(503)
        )
    }
    #[test]
    fn unknown_plugin() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.plugin();
        d.owners.replace(json!({}));
        assert_eq!(
            h.snapshot().unwrap().list(&h).unwrap()["servers"]
                .as_array()
                .unwrap()
                .len(),
            1
        )
    }
    #[test]
    fn mask() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.user.borrow_mut()["mcp_servers"]["demo"] =
            json!({"command":"local","args":["Bearer private"],"env":{"TOKEN":"private"}});
        let r = h.snapshot().unwrap().list(&h).unwrap();
        assert!(!r.to_string().contains("private"));
        assert_eq!(r["servers"][0]["env"]["TOKEN"], "***")
    }
    #[test]
    fn url() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.user.borrow_mut()["mcp_servers"]["demo"] =
            json!({"url":"https://host/?secret=private","headers":{"Authorization":"private"}});
        assert!(!h
            .snapshot()
            .unwrap()
            .list(&h)
            .unwrap()
            .to_string()
            .contains("private"))
    }
    #[test]
    fn permissions() {
        let d = Data::example();
        let h = Factory(d.clone()).open().unwrap();
        d.plugin();
        d.deny.set("demo");
        let v = h.snapshot().unwrap().list(&h).unwrap();
        assert_eq!(v["servers"][0]["name"], "portable")
    }
}

mod replacement {
    use super::*;
    #[test]
    fn clear() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        replace_servers(&mut h, &snap, &json!({"servers":{}})).unwrap();
        assert_eq!(d.user.borrow()["mcp_servers"], json!({}));
        assert_eq!(d.user.borrow()["other"], "keep");
    }
    #[test]
    fn no_op() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        replace_servers(
            &mut h,
            &snap,
            &json!({"servers":snap.config["mcp_servers"]}),
        )
        .unwrap();
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn missing() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        assert_eq!(replace_servers(&mut h, &snap, &json!({})), Err(422))
    }
    #[test]
    fn atomic() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{"a":{"url":URL},"b":{}}})),
            Err(400)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn race() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.user.borrow_mut()["x"] = json!(1);
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(409)
        )
    }
    #[test]
    fn deny_all() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.deny.set("replace_all");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(403)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn deny_read() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.deny.set("get");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(403)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn deny_change() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.deny.set("replace");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(403)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn managed() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.managed.set("");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(409)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn global() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.managed.set("mcp_servers");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(409)
        );
        assert_eq!(d.saved.get(), 0)
    }
    #[test]
    fn server() {
        let d = Data::example();
        let mut h = Handle(d.clone());
        let snap = h.snapshot().unwrap();
        d.managed.set("mcp_servers.demo");
        assert_eq!(
            replace_servers(&mut h, &snap, &json!({"servers":{}})),
            Err(409)
        );
        assert_eq!(d.saved.get(), 0)
    }
}
