#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use client::actor;
use fixture::{json, root, Value};
use support::*;

struct Filter(&'static str);
impl SchemaHost for Filter {
    fn rewrite(&self, mut d: Value, _: &Names) -> Option<Value> {
        match self.0 {
            "rename" => d["function"]["name"] = json!("other"),
            "bad_schema" => d["function"]["parameters"] = json!("bad"),
            "rewrite" if d["function"]["name"] == "first" => return None,
            _ => (),
        }
        Some(d)
    }
    fn sanitize(&self, d: Value) -> Option<Value> {
        (self.0 != "sanitize" || d["function"]["name"] != "zulu").then_some(d)
    }
    fn assemble(&self, _: Vec<Value>) -> Vec<Value> {
        panic!("policy listing must skip search assembly")
    }
}
fn check(case: &'static str, platform: &str) {
    let mut r = registry();
    let mut ctx = context();
    ctx.platform = platform.into();
    let mut cfg =
        json!({"mcp_servers":{"docs":{"enabled":true}},"platform_toolsets":{platform:["second"]}});
    let mut opts = BuildOptions::default();
    let mut groups = json!(["alpha"]);
    let mut expected = vec!["first", "zulu"];
    let mut source = if platform == "desktop" {
        "gui"
    } else {
        platform
    };
    match case {
        "empty" => {
            groups = json!([]);
            expected.clear()
        }
        "unknown" => {
            groups = json!(["missing"]);
            expected.clear()
        }
        "alias" => groups = json!(["alias"]),
        "multiple" => groups = json!(["alias", "alpha", "alias"]),
        "plugin" => {
            groups = json!(["extras"]);
            expected = vec!["extension"]
        }
        "platform" => {
            groups = json!(["project", "catalog"]);
            expected = match platform {
                "desktop" => vec!["catalog_entry", "project_view"],
                "tui" => vec!["project_view"],
                _ => vec![],
            }
        }
        "disabled" | "disabled_csv" => {
            cfg["agent"]["disabled_toolsets"] = if case == "disabled" {
                json!(["alpha"])
            } else {
                json!(" other, alpha ")
            };
            expected.clear()
        }
        "host_disabled" => {
            opts.selection.disabled.insert("alpha".into());
            expected.clear()
        }
        "host_allowed" => {
            opts.hosted = true;
            opts.hosted_allowed = Some(Names::from(["zulu".into()]));
            expected = vec!["zulu"]
        }
        "host_missing" => {
            opts.hosted = true;
            expected.clear()
        }
        "host_empty" => {
            opts.selection.enabled = Some(Names::new());
            expected.clear()
        }
        "host_alias" => opts.selection.enabled = Some(Names::from(["alias".into()])),
        "host_other" => {
            opts.selection.enabled = Some(Names::from(["extras".into()]));
            expected.clear()
        }
        "drop" => {
            opts.dropped.insert("first".into());
            expected = vec!["zulu"]
        }
        "no_environment" => {
            groups = json!(["private_group"]);
            expected.clear()
        }
        "environment" => {
            groups = json!(["private_group"]);
            opts.environment_keys.insert("ACCESS_KEY".into());
            expected = vec!["needs_key"]
        }
        "server" | "server_prefix" | "blocked_server" | "server_off" => {
            groups = match case {
                "server_prefix" => json!(["mcp-docs"]),
                "blocked_server" => json!(["docs", "no_mcp"]),
                _ => json!(["docs"]),
            };
            if case == "server_off" {
                cfg["mcp_servers"]["docs"]["enabled"] = json!(false)
            }
            expected = if matches!(case, "server" | "server_prefix") {
                vec!["mcp__docs__find"]
            } else {
                vec![]
            }
        }
        "single_query" => {
            ctx.single_query = true;
            groups = json!(["clarify"]);
            expected.clear()
        }
        "persistent" => {
            groups = json!(["clarify"]);
            expected = vec!["ask_user"]
        }
        "oneshot" => {
            source = "oneshot";
            groups = json!(["clarify"]);
            expected.clear()
        }
        "rewrite" => expected = vec!["zulu"],
        "sanitize" => expected = vec!["first"],
        "normal" | "rename" | "bad_schema" => (),
        _ => unreachable!(),
    }
    let mut data = policy(groups, cfg);
    data["platform"] = json!(platform);
    data["source"] = json!(source);
    let before = data.clone();
    let saved = opts.clone();
    let result = policy_tool_selection(&data, &mut r, &ctx, &opts, &Filter(case));
    assert_eq!(data, before);
    assert!(opts == saved);
    if matches!(case, "rename" | "bad_schema") {
        assert_eq!(result.err().unwrap().reason, "invalid_result");
        return;
    }
    let selection = result.unwrap();
    assert_eq!(
        selection.names(),
        expected.into_iter().map(String::from).collect::<Names>()
    );
    let mut scope = scope();
    scope.platform = platform.into();
    let view = SessionTools {
        scope: &scope,
        registry: &r,
        context: &ctx,
        selection: &selection,
        current: &|_| true,
    };
    let output = view.show(&actor(&["read"]), &params(), || Ok(())).unwrap();
    assert_eq!(output["total"], selection.names().len());
    for hidden in [
        "credential",
        "parameters",
        "ACCESS_KEY",
        "not_yours",
        "missing_dep",
        "Hidden sentence",
    ] {
        assert!(!output.to_string().contains(hidden), "{output}")
    }
}
macro_rules! cases{
    ($($name:ident),*)=>{$(mod $name{
        #[test]fn interactive(){super::check(stringify!($name),"tui")}
        #[test]fn desktop(){super::check(stringify!($name),"desktop")}
        #[test]fn terminal(){super::check(stringify!($name),"cli")}
    })*}
}
cases!(
    normal,
    empty,
    unknown,
    alias,
    multiple,
    plugin,
    platform,
    disabled,
    disabled_csv,
    host_disabled,
    host_allowed,
    host_missing,
    host_empty,
    host_alias,
    host_other,
    drop,
    no_environment,
    environment,
    server,
    server_prefix,
    blocked_server,
    server_off,
    single_query,
    persistent,
    rewrite,
    sanitize,
    rename,
    bad_schema
);
#[test]
fn one_shot_policy() {
    check("oneshot", "cli")
}
fn malformed(key: &str, v: Value) {
    let mut data = policy(json!(["alpha"]), json!({}));
    data[key] = v;
    assert!(policy_tool_selection(
        &data,
        &mut registry(),
        &context(),
        &BuildOptions::default(),
        &()
    )
    .is_err());
}
macro_rules! invalid{
    ($($name:ident=>$key:literal,$value:expr);*)=>{$(#[test]fn $name(){malformed($key,json!($value))})*}
}
invalid!(config_json=>"config_json","bad";request_json=>"request_json","[]";terminal_json=>"terminal_json","null";
invalid_source=>"source","unknown";different_surface=>"platform","desktop";empty_directory=>"cwd","relative";
scalar_toolsets=>"toolsets","alpha";non_text=>"toolsets",[4];invalid_flag=>"safe_mode",1);
#[test]
fn missing_registry_key() {
    let mut ctx = context();
    ctx.session_key.clear();
    let data = policy(json!(["alpha"]), json!({}));
    assert!(
        policy_tool_selection(&data, &mut registry(), &ctx, &BuildOptions::default(), &()).is_err()
    );
}
#[test]
fn plain_projection_counts_emitted_rows_and_orders_groups() {
    let rows = json!([null,{"function":{"name":"","description":"hidden"}},
        {"function":{"name":"z","description":"First. Second"}},
        {"function":{"name":"a","description":"短い説明\r\n非公開"}},
        {"function":{"name":"b","parameters":{"hidden":true}}},
        {"function":{"name":"c","description":"1.2.3"}},
        {"function":{"name":"d","description":"... "}}]);
    let v = show_tools(
        &actor(&["read"]),
        &params(),
        rows.as_array().unwrap(),
        |name| match name {
            "z" | "a" => Some("alpha".into()),
            "b" => Some(String::new()),
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(
        v,
        json!({"total":5,"sections":[
        {"name":"alpha","tools":[{"name":"a","description":"短い説明"},{"name":"z","description":"First."}]},
        {"name":"unknown","tools":[{"name":"b","description":""},{"name":"c","description":"1.2.3"},{"name":"d","description":"..."}]}]})
    )
}
#[test]
fn no_lookup_for_untrusted_input() {
    let a = actor(&["read"]);
    for p in [
        json!({}),
        json!({"session_id":"other"}),
        json!({"session_id":root(),"enabled":["all"]}),
        json!({"profile":"other","session_id":root()}),
    ] {
        assert!(
            show_tools(&a, &p, &[json!({"function":{"name":"x"}})], |_| panic!(
                "untrusted lookup"
            ))
            .is_err()
        )
    }
}
