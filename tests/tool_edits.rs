#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/tool_edits.rs"]
pub mod edits;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use edits::*;
use fixture::{json, Value};
fn groups() -> Toolsets {
    Toolsets::for_session(&support::registry(), "route")
}

fn check(case: &str, enable: bool) {
    let g = groups();
    let cat = catalog(&g);
    let mut cfg = config();
    let mut locks = vec![];
    let mut failure = None;
    let mut targets = vec!["file", "docs:find"];
    use EditError::*;
    match case {
        "ordered" => {
            targets = vec![
                " file ",
                " ",
                "docs:find",
                "unknown",
                "absent:x",
                "web",
                "missing:x",
                "absent:y",
                "unknown",
                "file",
            ]
        }
        "protected" => {
            targets = vec![
                "project",
                "catalog",
                "context_engine",
                "discord",
                "all",
                "*",
                "external",
            ]
        }
        "plugin" => targets = vec!["extras"],
        "mcp" => targets = vec!["docs:find", "docs:read", "docs:find"],
        "dotted" => targets = vec!["db.v2:read.item"],
        "multiple" => targets = vec!["db.v2:read", "docs:find", "other:find"],
        "csv" => {
            cfg["agent"]["disabled_toolsets"] = json!(" file, memory, search ");
            targets = vec!["file", "web"]
        }
        "defaults" => {
            cfg.as_object_mut().unwrap().remove("platform_toolsets");
            targets = vec!["web"]
        }
        "empty" => {
            targets = vec![];
            failure = Some(InvalidTargets)
        }
        "spaces" => {
            targets = vec![" ", "\t"];
            failure = Some(InvalidTargets)
        }
        "plugin_server" => {
            targets.push("managed:tool");
            failure = Some(PluginServer)
        }
        "plugin_override" => {
            cfg["mcp_servers"]["installed"] = json!({});
            targets.push("installed:tool");
            failure = Some(PluginServer)
        }
        "wrong_server" => {
            targets.push(":x");
            failure = Some(InvalidTargets)
        }
        "wrong_tool" => {
            targets.push("docs:");
            failure = Some(InvalidTargets)
        }
        "multi_colon" => {
            targets.push("docs:find:x");
            failure = Some(InvalidTargets)
        }
        "wildcard" => {
            targets.push("docs:*");
            failure = Some(InvalidTargets)
        }
        "slash" => {
            targets.push("docs:read/file");
            failure = Some(InvalidTargets)
        }
        "spaces_inside" => {
            targets.push("docs: find");
            failure = Some(InvalidTargets)
        }
        "malformed_servers" => {
            cfg["mcp_servers"] = json!([]);
            failure = Some(InvalidConfiguration)
        }
        "malformed_entry" => {
            cfg["mcp_servers"]["docs"] = json!("bad");
            failure = Some(InvalidConfiguration)
        }
        "malformed_filter" => {
            cfg["mcp_servers"]["docs"]["tools"] = json!("bad");
            failure = Some(InvalidConfiguration)
        }
        "malformed_exclude" => {
            cfg["mcp_servers"]["docs"]["tools"]["exclude"] = json!([3]);
            failure = Some(InvalidConfiguration)
        }
        "malformed_cli" => {
            cfg["platform_toolsets"]["cli"] = json!([false]);
            failure = Some(InvalidConfiguration)
        }
        "malformed_known" => {
            cfg["known_plugin_toolsets"] = json!(false);
            failure = Some(InvalidConfiguration)
        }
        "malformed_platform" => {
            cfg["platform_toolsets"] = json!([]);
            failure = Some(InvalidConfiguration)
        }
        "locked_group" => {
            locks.push("platform_toolsets.cli");
            targets = vec![if enable { "file" } else { "web" }];
            failure = Some(Locked)
        }
        "locked_parent" => {
            locks.push("mcp_servers");
            targets.push("docs:edit");
            failure = Some(Locked)
        }
        "locked_filter" => {
            locks.push("mcp_servers.docs.tools.exclude");
            targets.push("docs:edit");
            failure = Some(Locked)
        }
        "locked_metadata" => {
            locks.push("known_builtin_toolsets.cli");
            failure = Some(Locked)
        }
        "unrelated_lock" => locks.extend([
            "platform_toolsets.tui",
            "agent.max_turns",
            "mcp_servers.docs.headers",
        ]),
        "managed_shadow" => {
            cfg["platform_toolsets.cli"] = json!(["shadow"]);
            targets = vec![if enable { "file" } else { "web" }];
            failure = Some(InvalidConfiguration)
        }
        "missing_only" => targets = vec!["z:y", "b:c", "z:a"],
        "unchanged" => targets = vec![if enable { "docs:open" } else { "docs:find" }],
        "standard" => (),
        _ => unreachable!(),
    }
    let before = cfg.clone();
    let names = strings(&targets);
    let result = cat.plan_cli(&cfg, &names, enable, &plugins(), &locks);
    assert_eq!(cfg, before);
    if let Some(e) = failure {
        assert_eq!(result.err(), Some(e));
        return;
    }
    let edit = result.unwrap();
    let next = edit.patch.apply(&cfg, &locks).unwrap();
    assert_eq!(
        next["platform_toolsets"]["tui"],
        cfg["platform_toolsets"]["tui"]
    );
    assert_eq!(next["agent"]["max_turns"], 8);
    assert_eq!(next["unrelated"], cfg["unrelated"]);
    assert_eq!(
        next["mcp_servers"]["docs"]["headers"],
        cfg["mcp_servers"]["docs"]["headers"]
    );
    assert_eq!(next["mcp_servers"]["docs"]["tools"]["other"], "keep");
    assert!(!json!(edit.patch.set).to_string().contains("PRIVATE"));
    assert_eq!(
        edit.enabled_toolsets,
        g.for_platform(&next, "cli", false).enabled.unwrap()
    );
    match case {
        "ordered" => {
            assert_eq!(edit.changed, ["file", "docs:find", "web", "file"]);
            assert_eq!(edit.unknown, ["unknown", "unknown"]);
            assert_eq!(edit.missing_servers, edits::names(&["missing", "absent"]));
        }
        "protected" => {
            assert_eq!(edit.unknown, names);
            assert_eq!(cfg, next)
        }
        "missing_only" => {
            assert_eq!(edit.missing_servers, edits::names(&["b", "z"]));
            assert!(edit.changed.is_empty());
            assert_eq!(cfg, next)
        }
        "plugin" => assert_eq!(edit.enabled_toolsets.contains("extras"), enable),
        "csv" if enable => assert_eq!(next["agent"]["disabled_toolsets"], json!(["memory"])),
        "defaults" => assert_eq!(edit.enabled_toolsets.contains("web"), enable),
        "unchanged" => assert!(edit.patch.set.is_empty()),
        _ => assert_eq!(edit.changed, names),
    }
    for target in &edit.changed {
        if let Some((server, tool)) = target.split_once(':') {
            let exclude = next["mcp_servers"][server]["tools"]["exclude"]
                .as_array()
                .unwrap();
            assert_eq!(
                exclude.iter().filter(|item| *item == tool).count(),
                usize::from(!enable)
            )
        } else {
            assert_eq!(edit.enabled_toolsets.contains(target), enable)
        }
    }
    let again = cat
        .plan_cli(&next, &names, enable, &plugins(), &locks)
        .unwrap();
    assert!(again.patch.set.is_empty());
}
macro_rules! cases{
    ($($case:ident),*)=>{$(mod $case{
        #[test]fn enable(){super::check(stringify!($case),true)}
        #[test]fn disable(){super::check(stringify!($case),false)}
    })*}
}
cases!(
    standard,
    ordered,
    protected,
    plugin,
    mcp,
    dotted,
    multiple,
    csv,
    defaults,
    empty,
    spaces,
    plugin_server,
    plugin_override,
    wrong_server,
    wrong_tool,
    multi_colon,
    wildcard,
    slash,
    spaces_inside,
    malformed_servers,
    malformed_entry,
    malformed_filter,
    malformed_exclude,
    malformed_cli,
    malformed_known,
    malformed_platform,
    locked_group,
    locked_parent,
    locked_filter,
    locked_metadata,
    unrelated_lock,
    managed_shadow,
    missing_only,
    unchanged
);

fn filtered(mode: &str) {
    let mut cfg = config();
    cfg["mcp_servers"]["docs"]["tools"] = match mode {
        "include" => json!({"include":["find"]}),
        "empty" => json!({"include":[]}),
        "deny" => json!({"exclude":["find"]}),
        "wildcard" => json!({"exclude":["fi*"]}),
        "other" => json!({"exclude":["write"]}),
        "invalid" => json!({"exclude":1}),
        "bad_entry" => json!({"include":[false]}),
        "missing" => Value::Null,
        _ => unreachable!(),
    };
    let p = support::policy(json!(["docs"]), cfg);
    let selection = support::policy_tool_selection(
        &p,
        &mut support::registry(),
        &support::context(),
        &Default::default(),
        &(),
    )
    .unwrap();
    assert_eq!(
        selection.names().contains("mcp__docs__find"),
        matches!(mode, "include" | "other" | "missing")
    )
}
macro_rules! filters{($($name:ident),*)=>{mod filters{$(#[test]fn $name(){super::filtered(stringify!($name))})*}}}
filters!(include, empty, deny, wildcard, other, invalid, bad_entry, missing);
