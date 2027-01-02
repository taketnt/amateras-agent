#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_settings.rs"]
pub mod support;
use fixture::json;
use fixture::Value;
use support::*;
fn skills(values: Value) -> Value {
    json!({"disabled_skills":values})
}
fn tools(values: Value) -> Value {
    json!({"enabled_toolsets":values})
}
fn mcp(values: Value) -> Value {
    json!({"enabled_mcp_servers":values})
}
fn launch(f: &mut Panel, name: &str, v: Value) {
    f.runtime.settings.launch_mcp.insert(name.into(), v);
}
#[test]
fn clean_and_sort_skills() {
    let mut f = setup();
    f.applied(skills(json!([" b ", "a", "b", "", "  "])), "skills", true);
    assert_eq!(f.config()["skills"]["disabled"], json!(["a", "b"]));
}
#[test]
fn essential_skills_cannot_be_disabled() {
    let mut f = setup();
    f.runtime.settings.essential.insert("important".into());
    f.applied(skills(json!(["important", "ordinary"])), "skills", true);
    assert_eq!(f.config()["skills"]["disabled"], json!(["ordinary"]));
}
#[test]
fn skill_siblings_survive_clear() {
    let mut f = setup();
    f.seed(
        "skills:\n  disabled: [old]\n  platform_disabled:\n    cli: [local]\n  paths: [extra]\n",
    );
    f.applied(skills(json!([])), "skills", true);
    assert_eq!(
        f.config()["skills"],
        json!({"disabled":[],"platform_disabled":{"cli":["local"]},"paths":["extra"]})
    );
}
#[test]
fn malformed_skills_section_preserved() {
    let mut f = setup();
    f.seed("skills: broken\n");
    f.applied(skills(json!(["x"])), "skills", false);
    assert_eq!(f.config()["skills"], "broken");
}
#[test]
fn lock_on_ancestor_or_leaf() {
    for key in ["skills", "skills.disabled", "skills.disabled.0"] {
        let mut f = setup();
        f.seed("skills:\n  disabled: [alpha]\n");
        f.lock(key);
        f.applied(skills(json!(["beta"])), "skills", false);
        assert_eq!(f.count(), 0);
    }
}
#[test]
fn unrelated_leaf_lock() {
    let mut f = setup();
    f.lock("skills.paths");
    f.applied(skills(json!(["alpha"])), "skills", true);
}
#[test]
fn dotted_keys_cannot_redirect_selection() {
    let mut f = setup();
    f.seed("skills.disabled: [unchanged]\n");
    f.applied(skills(json!(["beta"])), "skills", false);
    assert_eq!(f.config()["skills.disabled"], json!(["unchanged"]));
}
#[test]
fn control_characters_in_names() {
    let mut f = setup();
    for (key, p) in [
        ("skills", skills(json!(["ab\ncd"]))),
        ("toolsets", tools(json!(["a\tb"]))),
        ("mcp_servers", mcp(json!(["x\ry"]))),
    ] {
        f.applied(p, key, false);
    }
    assert_eq!(f.count(), 0);
}
#[test]
fn replace_only_configurable_cli_entries() {
    let mut f = setup();
    f.seed("platform_toolsets:\n  cli: [file, no_mcp, amateras-cli, user-kit]\n  cron: [file]\n");
    f.applied(tools(json!([" web ", "web"])), "toolsets", true);
    let cfg = f.config();
    assert_eq!(cfg["platform_toolsets"]["cli"], json!(["user-kit", "web"]));
    assert_eq!(cfg["platform_toolsets"]["cron"], json!(["file"]));
    assert_eq!(cfg["known_builtin_toolsets"]["cli"], json!(["file", "web"]));
}
#[test]
fn empty_toolset_selection_clears_pin() {
    let mut f = setup();
    f.seed("platform_toolsets:\n  cli: [web]\n  cron: [file]\n");
    f.applied(tools(json!([])), "toolsets", true);
    assert_eq!(f.config()["platform_toolsets"], json!({"cron":["file"]}));
}
#[test]
fn no_pin_no_write() {
    let mut f = setup();
    f.applied(tools(json!([])), "toolsets", true);
    assert!(!f.path().exists());
    assert_eq!(f.count(), 0);
}
#[test]
fn clears_only_covered_suppressions() {
    let mut f = setup();
    f.seed("agent:\n  disabled_toolsets: [search, file, web]\n  keep: true\n");
    f.applied(tools(json!(["web"])), "toolsets", true);
    assert_eq!(
        f.config()["agent"],
        json!({"disabled_toolsets":["file"],"keep":true})
    );
}
#[test]
fn locked_suppression_blocks_whole_tool_edit() {
    let mut f = setup();
    f.seed("agent:\n  disabled_toolsets: [search]\n");
    f.lock("agent.disabled_toolsets");
    f.applied(tools(json!(["web"])), "toolsets", false);
    assert!(f.config().get("platform_toolsets").is_none());
    assert_eq!(f.count(), 0);
}
#[test]
fn locked_known_list_is_not_partial() {
    let mut f = setup();
    f.lock("known_builtin_toolsets.cli");
    f.applied(tools(json!(["web"])), "toolsets", false);
    assert!(!f.path().exists());
}
#[test]
fn unknown_and_restricted_groups_refused() {
    for name in ["not-installed", "discord", "context_engine", "hidden:tool"] {
        let mut f = setup();
        f.applied(tools(json!(["web", name])), "toolsets", false);
        assert!(!f.path().exists());
    }
}
#[test]
fn malformed_existing_toolsets() {
    for raw in [
        "platform_toolsets: broken",
        "platform_toolsets:\n  cli: [web, 2]",
        "known_builtin_toolsets: [web]",
        "agent:\n  disabled_toolsets: true",
    ] {
        let mut f = setup();
        f.seed(raw);
        f.applied(tools(json!(["web"])), "toolsets", false);
        assert_eq!(fs::read_to_string(f.path()).unwrap(), raw);
    }
}
#[test]
fn known_plugins_recorded_including_unselected() {
    let mut f = setup();
    for name in ["plug", "spare"] {
        f.runtime.settings.plugins.insert(name.into());
        f.runtime
            .settings
            .groups
            .create_custom_toolset(
                name,
                Toolset {
                    tools: ["tool".into()].into(),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    f.seed("platform_toolsets:\n  cli: [spare]\n");
    f.applied(tools(json!(["plug"])), "toolsets", true);
    let cfg = f.config();
    assert_eq!(
        cfg["known_plugin_toolsets"]["cli"],
        json!(["plug", "spare"])
    );
    assert_eq!(cfg["platform_toolsets"]["cli"], json!(["plug"]));
}
#[test]
fn plugin_for_other_platform_excluded() {
    let mut f = setup();
    f.runtime.settings.plugins.insert("plug".into());
    f.runtime
        .settings
        .groups
        .create_custom_toolset(
            "plug",
            Toolset {
                platforms: ["cron".into()].into(),
                ..Default::default()
            },
        )
        .unwrap();
    f.applied(tools(json!(["plug"])), "toolsets", false);
}
#[test]
fn migrate_mcp_toggles_preserves_transport() {
    let mut f = setup();
    f.seed("mcp_servers:\n  alpha:\n    command: local\n    disabled: true\n  beta:\n    url: https://example.invalid\n    enabled: true\n  ignored: false\n");
    f.applied(mcp(json!([" alpha ", "alpha"])), "mcp_servers", true);
    let cfg = f.config();
    assert_eq!(
        cfg["mcp_servers"]["alpha"],
        json!({"command":"local","enabled":true})
    );
    assert_eq!(
        cfg["mcp_servers"]["beta"],
        json!({"url":"https://example.invalid","enabled":false})
    );
    assert_eq!(cfg["mcp_servers"]["ignored"], false);
}
#[test]
fn empty_mcp_selection_disables_instead_of_deleting() {
    let mut f = setup();
    f.seed("mcp_servers:\n  old:\n    command: local\n    disabled: false\n");
    f.applied(mcp(json!([])), "mcp_servers", true);
    assert_eq!(
        f.config()["mcp_servers"]["old"],
        json!({"command":"local","enabled":false})
    );
}
#[test]
fn raw_environment_references_preserved() {
    let mut f = setup();
    let entry = json!({"command":"local","args":["run"],"env":{"EXAMPLE":"${EXAMPLE}"}});
    launch(&mut f, "one", entry);
    let v = f.edit(mcp(json!(["one"])));
    assert_eq!(v["ok"], true);
    assert!(!v.to_string().contains("EXAMPLE"));
    assert_eq!(
        f.config()["mcp_servers"]["one"]["env"]["EXAMPLE"],
        "${EXAMPLE}"
    );
}
#[test]
fn authorization_template_not_expanded() {
    let mut f = setup();
    launch(
        &mut f,
        "one",
        json!({"url":"https://example.invalid/mcp","headers":{"Authorization":"Bearer ${TOKEN}"}}),
    );
    f.applied(mcp(json!(["one"])), "mcp_servers", true);
    assert_eq!(
        f.config()["mcp_servers"]["one"]["headers"]["Authorization"],
        "Bearer ${TOKEN}"
    );
}
#[test]
fn existing_mcp_definition_wins() {
    let mut f = setup();
    f.seed("mcp_servers:\n  one:\n    command: existing\n");
    launch(&mut f, "one", json!({"command":"different"}));
    f.applied(mcp(json!(["one"])), "mcp_servers", true);
    assert_eq!(f.config()["mcp_servers"]["one"]["command"], "existing");
}
#[test]
fn unknown_mcp_name_skipped() {
    let mut f = setup();
    f.applied(mcp(json!(["unknown"])), "mcp_servers", true);
    assert!(!f.path().exists());
}
#[test]
fn suspicious_raw_templates_do_not_disable_existing_servers() {
    for entry in [
        json!({"command":"local","env":{"TOKEN":"private"}}),
        json!({"command":"local","api_key":"private"}),
        json!({"url":"https://host.invalid?token=private"}),
        json!({"url":"https://host.invalid","headers":{"Authorization":"Bearer private"}}),
        json!({"url":"file:///private"}),
        json!({"command":""}),
    ] {
        let mut f = setup();
        f.seed("mcp_servers:\n  old:\n    enabled: true\n");
        launch(&mut f, "new", entry);
        f.applied(mcp(json!(["new"])), "mcp_servers", false);
        assert_eq!(f.config()["mcp_servers"]["old"]["enabled"], true);
        assert_eq!(f.count(), 0);
    }
}
#[test]
fn locked_legacy_disabled_flag_cannot_appear_enabled() {
    let mut f = setup();
    f.seed("mcp_servers:\n  old:\n    disabled: true\n    enabled: true\n");
    f.lock("mcp_servers.old.disabled");
    f.applied(mcp(json!(["old"])), "mcp_servers", false);
    assert_eq!(f.config()["mcp_servers"]["old"]["disabled"], true);
}
#[test]
fn mixed_request_has_one_approved_proposal() {
    let mut f = setup();
    f.seed("unrelated: keep\n");
    launch(&mut f, "one", json!({"command":"example"}));
    let r=f.edit(json!({"model":"alpha","provider":"anthropic","disabled_skills":["x"],"enabled_toolsets":["web"],"enabled_mcp_servers":["one"]}));
    assert_eq!(
        r,
        json!({"ok":true,"applied":{"skills":true,"toolsets":true,"model":true,"mcp_servers":true}})
    );
    assert_eq!(f.count(), 1);
    let (before, after) = &f.runtime.approvals.borrow()[0];
    assert_eq!(before, &json!({"unrelated":"keep"}));
    assert_eq!(after, &f.config());
    assert_eq!(after["unrelated"], "keep");
}
#[test]
fn partial_result_for_independently_locked_sections() {
    let mut f = setup();
    f.lock("platform_toolsets");
    f.lock("skills");
    let r=f.edit(json!({"model":"beta","provider":"anthropic","enabled_toolsets":["web"],"disabled_skills":["x"],"description":"note"}));
    assert_eq!(r["ok"], false);
    assert_eq!(
        r["applied"],
        json!({"skills":false,"toolsets":false,"model":true,"description":true})
    );
    assert_eq!(f.config()["model"]["default"], "beta");
    assert_eq!(f.app.doc()["description"], "note");
}
#[test]
fn replay_does_not_republish() {
    let mut f = setup();
    let p = json!({"disabled_skills":["a"],"enabled_toolsets":["web"]});
    f.edit(p.clone());
    f.edit(p);
    assert_eq!(f.count(), 1);
}
