use amateras_agent::hermes_cli::{
    plugins_admission::Selection,
    plugins_auto_update::{auto_update_state, clear_check_marker},
    plugins_cmd::find_plugin_entry,
    plugins_cmd_toggle::plan_toggle,
    plugins_settings::fields::{plugin_settings_fields, settings_patch},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};
#[path = "transfer/temp.rs"]
mod temp;
fn entries() -> Vec<Value> {
    vec![
        json!({"name":"exa","key":"web/search","source":"user"}),
        json!({"name":"line","key":"line","source":"git"}),
    ]
}
fn selection() -> Selection {
    Selection {
        expected_config: Some("revision".into()),
        ..Default::default()
    }
}
#[test]
fn priority() {
    let mut list = entries();
    let installs = BTreeMap::from([("web/search".into(), json!({"catalog_name":"search-kit"}))]);
    for alias in [" web/search ", "exa", "search", "search-kit"] {
        assert_eq!(find_plugin_entry(&list, &installs, alias), Some(&list[0]))
    }
    list.push(json!({"name":"exa","key":"other/search","source":"git"}));
    for name in ["search", "exa", "unknown", "../search", ""] {
        assert!(find_plugin_entry(&list, &installs, name).is_none())
    }
    list.push(json!({"name":"slack","key":"exa","source":"bundled"}));
    assert_eq!(find_plugin_entry(&list, &installs, "exa"), Some(&list[3]));
    list.push(list[0].clone());
    assert!(find_plugin_entry(&list, &installs, "web/search").is_none());
    assert!(find_plugin_entry(&list, &installs, "search-kit").is_none())
}
#[test]
fn admitted_keys_only() {
    for key in [
        "", ".", "a.b", "../x", "a//b", "x/", "/x", "a\\b", "x\n", "a b",
    ] {
        let mut list = entries();
        list[0]["key"] = json!(key);
        assert!(
            find_plugin_entry(&list, &BTreeMap::new(), "exa").is_none(),
            "{key}"
        )
    }
}
#[test]
fn toggle_aliases_and_idempotence() {
    let mut list = entries();
    let mut before = selection();
    before.disabled = [
        "exa".into(),
        "search".into(),
        "web/search".into(),
        "line".into(),
    ]
    .into();
    let on = plan_toggle(&list, &list[0], before, true).unwrap().unwrap();
    assert_eq!(on.plugin.as_deref(), Some("web/search"));
    assert_eq!(json!(on.settled), json!(["exa", "search", "web/search"]));
    assert_eq!(json!(on.disabled), json!(["line"]));
    assert_eq!(json!(on.enabled), json!(["web/search"]));
    let off = plan_toggle(&list, &list[0], on, false).unwrap().unwrap();
    assert!(off.enabled.is_empty() && off.plugin.is_none());
    assert!(plan_toggle(&list, &list[0], off, false).unwrap().is_none());
    list[0]["disabled_by_update"] = json!(true);
    let mut before = selection();
    before.disabled.insert("web/search".into());
    assert!(plan_toggle(&list, &list[0], before, false)
        .unwrap()
        .is_some());
}
#[test]
fn avoid_changing_another_plugin() {
    let mut list = entries();
    assert!(plan_toggle(&list, &list[0], Selection::default(), true).is_err());
    list.push(json!({"key":"other/search","name":"slack"}));
    let mut before = selection();
    before.disabled.insert("search".into());
    assert!(plan_toggle(&list, &list[0], before, true).is_err());
    list.push(json!({"key":"search","name":"teams"}));
    let mut before = selection();
    before.disabled.insert("search".into());
    let on = plan_toggle(&list, &list[0], before, true).unwrap().unwrap();
    assert!(on.disabled.contains("search") && !on.settled.contains("search"));
}
fn schema() -> Value {
    json!({"ui.color":{"choices":["red","blue"]},"enabled":{"type":"bool"},"count":{"type":"int"},
        "token":{"secret":true},"data":{"type":"object"},"label":{"type":"string"}})
}
#[test]
fn typed_batch_and_projection() {
    let schema = schema();
    let schema = schema.as_object().unwrap();
    let doc = json!({"plugins":{"entries":{"web/search":{"settings":{"ui":{"other":4}}}}}});
    let v = json!({"ui.color":"red","count":3,"enabled":true,"label":"Test","data":{"k":"v"}});
    let (patch, written) =
        settings_patch(&doc, "web/search", schema, v.as_object().unwrap()).unwrap();
    assert_eq!(written.len(), 5);
    for lock in [
        "plugins",
        "plugins.entries",
        "plugins.entries.web/search.settings.ui",
        "plugins.entries.web/search.settings.ui.color",
    ] {
        assert!(patch.apply(&doc, &[lock]).is_err(), "{lock}");
    }
    let new = patch.apply(&doc, &["plugins.entries.other"]).unwrap();
    let settings = &new["plugins"]["entries"]["web/search"]["settings"];
    assert_eq!(settings["ui"], json!({"color":"red","other":4}));
    let rows = plugin_settings_fields("web/search", schema, settings, |_| false);
    assert_eq!(
        rows.iter().find(|v| v["key"] == "ui.color").unwrap()["value"],
        "red"
    );
}
#[test]
fn invalid_part_rejects_batch() {
    let schema = schema();
    for (k, v) in [
        ("ui.color", json!("green")),
        ("enabled", json!(1)),
        ("count", json!("1")),
        ("token", json!("secret")),
        ("label", json!(false)),
        ("unknown", json!(1)),
        ("data", json!("[]")),
    ] {
        let input = json!({"count":4,(k):v});
        assert!(
            settings_patch(
                &json!({}),
                "exa",
                schema.as_object().unwrap(),
                input.as_object().unwrap()
            )
            .is_err(),
            "{k}"
        );
    }
    for doc in [
        json!({"plugins.entries":{}}),
        json!({"plugins":{"entries":[]}}),
        json!({"plugins":{"entries":{"exa":{"settings":{"ui.color":"red"}}}}}),
    ] {
        assert!(settings_patch(
            &doc,
            "exa",
            schema.as_object().unwrap(),
            json!({"ui.color":"blue"}).as_object().unwrap()
        )
        .is_err());
    }
}
#[test]
fn local_policy() {
    assert_eq!(
        auto_update_state(&json!({})),
        json!({"auto_apply":true,"check_hours":24.0})
    );
    for (value, expected) in [
        (json!("OFF"), false),
        (json!("on"), true),
        (json!(0), false),
        (json!(null), true),
    ] {
        let cfg = json!({"plugins":{"auto_apply":value,"auto_update_check_hours":-1}});
        assert_eq!(
            auto_update_state(&cfg),
            json!({"auto_apply":expected,"check_hours":0.0})
        );
    }
    let home = temp::Temp::new();
    clear_check_marker(&home.0).unwrap();
    let dir = home.0.join("plugin-update-checks");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("last-run"), "marker").unwrap();
    fs::write(dir.join("results.json"), "retain").unwrap();
    clear_check_marker(&home.0).unwrap();
    assert!(!dir.join("last-run").exists() && dir.join("results.json").exists());
}
#[cfg(unix)]
#[test]
fn marker_cannot_follow_link() {
    use std::os::unix::fs::symlink;
    let home = temp::Temp::new();
    let other = temp::Temp::new();
    fs::write(other.0.join("last-run"), "unrelated").unwrap();
    symlink(&other.0, home.0.join("plugin-update-checks")).unwrap();
    assert!(clear_check_marker(&home.0).is_err());
    assert!(other.0.join("last-run").exists());
}
