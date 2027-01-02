#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_editor.rs"]
pub mod support;
use fixture::json;
use support::*;
#[test]
fn empty_editor() {
    let mut a = setup();
    assert_eq!(
        a.ok(INFO, json!({})),
        json!({"name":"work","description":"","soul":"","model":{"provider":"","default":""},"skills":[],"toolsets":[],"toolsets_pinned":false,"mcp_servers":[]})
    );
    assert_eq!(a.edit(json!({})), json!({"ok":true,"applied":{}}));
    assert!(!a.path("profile.yaml").exists());
}
#[test]
fn model_and_skill_allowlist() {
    let mut a = setup();
    a.backend.cfg = json!({"model":{"provider":"provider","default":"model","api_key":"private"},"skills":{"disabled":["ALPHA"]},"key":"private"});
    a.backend.skills = vec!["Alpha".into(), "Beta".into()];
    let v = a.ok(INFO, json!({}));
    assert_eq!(v["model"], json!({"provider":"provider","default":"model"}));
    assert_eq!(
        v["skills"],
        json!([{"name":"Alpha","enabled":false},{"name":"Beta","enabled":true}])
    );
    assert!(!v.to_string().contains("private"));
}
#[test]
fn pinned_toolsets() {
    let mut a = setup();
    a.backend.tools = vec![
        json!({"name":"local","enabled":true,"label":"Local","description":"local tools","tool_count":4}),
    ];
    a.backend.pinned = true;
    let v = a.ok(INFO, json!({}));
    assert_eq!(v["toolsets"], json!(a.backend.tools));
    assert_eq!(v["toolsets_pinned"], true);
}
#[test]
fn toolset_extra_fields_refused() {
    let mut a = setup();
    a.backend.tools = vec![json!({"name":"bad","token":"secret"})];
    let r = a.send(INFO, json!({}));
    assert!(r.get("error").is_some());
    assert!(!r.to_string().contains("secret"));
}
#[test]
fn mcp_legacy_disabled_transport_and_order() {
    let mut a = setup();
    a.backend.cfg = json!({"mcp_servers":{
 "z":{"url":"https://private","transport":"sse","headers":{"token":"private"}},
 "a":{"disabled":true,"command":"private"},"ignored":17,"b":{"enabled":false,"url":"https://private"}}});
    let v = a.ok(INFO, json!({}));
    assert_eq!(
        v["mcp_servers"],
        json!([
 {"name":"a","enabled":false,"transport":"stdio"},{"name":"b","enabled":false,"transport":"http"},{"name":"z","enabled":true,"transport":"sse"}])
    );
    assert!(!v.to_string().contains("private"));
}
#[test]
fn bom_and_replacement_characters() {
    let mut a = setup();
    fs::write(a.path("SOUL.md"), b"\xef\xbb\xbftext\xff").unwrap();
    fs::write(a.path("profile.yaml"), "\u{feff}{\"description\":\"説明\"}").unwrap();
    let v = a.ok(INFO, json!({}));
    assert_eq!(v["soul"], "text�");
    assert_eq!(v["description"], "説明");
}
#[test]
fn edit_description_preserves_unrelated_fields() {
    let mut a = setup();
    a.seed(json!({"other":{"name":"kept"},"description_auto":true}));
    assert_eq!(
        a.edit(json!({"description":"  日本語\n"})),
        json!({"ok":true,"applied":{"description":true}})
    );
    assert_eq!(
        a.doc(),
        json!({"description":"日本語","description_auto":false,"other":{"name":"kept"}})
    );
    a.no_temp();
}
#[test]
fn soul_roundtrip_including_empty() {
    let mut a = setup();
    for s in ["最初\n次の行\n", ""] {
        assert_eq!(a.edit(json!({"soul":s}))["applied"]["soul"], true);
        assert_eq!(a.ok(INFO, json!({}))["soul"], s);
    }
    assert!(!a.path("profile.yaml").exists());
    a.no_temp();
}
#[test]
fn independent_sections_one_document_update() {
    let mut a = setup();
    let v = a.edit(json!({"soul":"new","description":"desc","ui_meta":{"x":1}}));
    assert_eq!(v["ok"], true);
    assert_eq!(a.backend.writes.get(), 1);
    assert_eq!(a.doc()["description"], "desc");
    assert_eq!(a.doc()["ui_meta"]["x"], 1);
    assert_eq!(fs::read_to_string(a.path("SOUL.md")).unwrap(), "new");
}
#[test]
fn unsupported_changes_reported_not_applied() {
    let mut a = setup();
    let v=a.edit(json!({"model":"x","provider":"custom","enabled_toolsets":[],"disabled_skills":[],"enabled_mcp_servers":[],"description":"ok"}));
    assert_eq!(
        v,
        json!({"ok":false,"applied":{"model":false,"skills":false,"toolsets":false,"mcp_servers":false,"description":true}})
    );
    assert_eq!(a.doc()["description"], "ok");
    assert!(!a.path("config.yaml").exists());
}
#[test]
fn missing_revision_is_zero() {
    let mut a = setup();
    let r = a.edit(patch(json!({"theme":"night"}), json!({"theme":0})));
    assert_eq!(
        r,
        json!({"ok":true,"applied":{"ui_meta":true,"ui_meta_revisions":{"theme":1}}})
    );
    assert_eq!(
        a.doc(),
        json!({"ui_meta":{"theme":"night"},"_ui_meta_revisions":{"theme":1}})
    );
}
#[test]
fn stale_revision_rejects_entire_patch() {
    let mut a = setup();
    let old = json!({"ui_meta":{"x":1,"y":2},"_ui_meta_revisions":{"x":1,"y":2}});
    a.seed(old.clone());
    let v = a.edit(patch(json!({"x":7,"y":8}), json!({"x":1,"y":1})));
    assert_eq!(
        v,
        json!({"ok":false,"applied":{"ui_meta":false,"ui_meta_conflicts":{"y":{"expected":1,"actual":2}},"ui_meta_revisions":{"x":1,"y":2}}})
    );
    assert_eq!(a.doc(), old);
    assert_eq!(a.backend.writes.get(), 0);
}
#[test]
fn missing_expected_key_conflicts() {
    let mut a = setup();
    let v = a.edit(patch(json!({"x":1}), json!({"other":0})));
    assert_eq!(
        v["applied"]["ui_meta_conflicts"]["x"],
        json!({"expected":null,"actual":0})
    );
    assert!(!a.path("profile.yaml").exists());
}
#[test]
fn negative_expected_conflicts() {
    let mut a = setup();
    let v = a.edit(patch(json!({"x":"bad"}), json!({"x":-1})));
    assert_eq!(
        v["applied"]["ui_meta_conflicts"]["x"],
        json!({"actual":0,"expected":-1})
    );
}
#[test]
fn bool_revision_wire_rejected() {
    let mut a = setup();
    a.fail(
        EDIT,
        patch(json!({"x":"bad"}), json!({"x":true})),
        4001,
        "invalid_params",
    );
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn disjoint_writers_keep_each_other() {
    let mut a = setup();
    for k in ["theme", "layout"] {
        let mut ui = json!({});
        ui[k] = json!("new");
        assert_eq!(a.edit(patch(ui, json!({"theme":0,"layout":0})))["ok"], true);
    }
    assert_eq!(a.doc()["ui_meta"], json!({"theme":"new","layout":"new"}));
}
#[test]
fn tombstone_prevents_stale_recreation() {
    let mut a = setup();
    a.edit(json!({"ui_meta":{"x":1}}));
    a.edit(patch(json!({"x":null}), json!({"x":1})));
    assert!(a.doc().get("ui_meta").is_none());
    assert_eq!(a.doc()["_ui_meta_revisions"]["x"], 2);
    let v = a.edit(patch(json!({"x":2}), json!({"x":1})));
    assert_eq!(v["ok"], false);
    assert!(a.doc().get("ui_meta").is_none());
    assert_eq!(
        a.edit(patch(json!({"x":3}), json!({"x":2})))["applied"]["ui_meta_revisions"]["x"],
        3
    );
}
#[test]
fn conflict_allows_independent_description() {
    let mut a = setup();
    let v=a.edit(json!({"ui_meta":{"x":1},"ui_meta_expected_revisions":{"x":5},"description":"still applied"}));
    assert_eq!(v["ok"], false);
    assert_eq!(v["applied"]["description"], true);
    assert_eq!(
        a.doc(),
        json!({"description":"still applied","description_auto":false})
    );
}
#[test]
fn unversioned_nested_value_replaces_top_level() {
    let mut a = setup();
    a.seed(json!({"ui_meta":{"x":{"old":1},"z":true},"_ui_meta_revisions":{"x":5,"z":7}}));
    let r = a.edit(json!({"ui_meta":{"x":{"new":1}}}));
    assert_eq!(r["applied"]["ui_meta_revisions"], json!({"x":6}));
    assert_eq!(a.doc()["ui_meta"], json!({"x":{"new":1},"z":true}));
    assert_eq!(a.doc()["_ui_meta_revisions"]["z"], 7);
}
#[test]
fn presentation_cleans_versions_and_tracks_avatar() {
    let mut a = setup();
    let doc = json!({"_ui_meta_revisions":{"x":-5,"y":true,"z":2.0,"a":4,"s":"3"},"ui_meta":{"name":"visible"},"private":"never"});
    let v = presentation(&doc, &a.path(""));
    assert_eq!(
        v,
        json!({"ui_meta":{"name":"visible"},"ui_meta_revisions":{"x":0,"a":4},"has_avatar":false})
    );
    a.ok(SET, upload(JPG));
    assert_eq!(presentation(&doc, &a.path(""))["has_avatar"], true);
}
#[test]
fn absent_meta_still_advertises_revisions() {
    let a = setup();
    assert_eq!(
        presentation(&json!({}), &a.path("")),
        json!({"ui_meta_revisions":{},"has_avatar":false})
    );
}
#[test]
fn ascii_json_size_boundary() {
    let mut a = setup();
    let s = "x".repeat(65536 - 9);
    assert_eq!(a.edit(json!({"ui_meta":{"x":s}}))["ok"], true);
    assert_eq!(
        a.edit(json!({"ui_meta":{"x":format!("{s}x")}}))["ok"],
        false
    );
    assert_eq!(a.backend.writes.get(), 1);
}
#[test]
fn escaped_unicode_size_boundary() {
    let mut a = setup();
    let v = a.edit(json!({"ui_meta":{"icon":"🌸".repeat(6000)}}));
    assert_eq!(v["ok"], false);
    assert_eq!(a.backend.writes.get(), 0);
}
#[test]
fn invalid_document_not_overwritten() {
    let mut a = setup();
    for s in ["invalid", "[]", "false"] {
        fs::write(a.path("profile.yaml"), s).unwrap();
        assert_eq!(a.ok(INFO, json!({}))["description"], "");
        a.fail(
            EDIT,
            json!({"description":"new"}),
            5064,
            "profile_configuration_failed",
        );
        assert_eq!(fs::read_to_string(a.path("profile.yaml")).unwrap(), s);
    }
}
#[test]
fn stale_encoding_does_not_overwrite_external_update() {
    let mut a = setup();
    a.seed(json!({"original":1}));
    a.backend.change = true;
    a.fail(
        EDIT,
        json!({"ui_meta":{"a":"new"}}),
        5064,
        "profile_configuration_failed",
    );
    assert_eq!(a.doc(), json!({"concurrent":true}));
    a.no_temp();
}
#[test]
fn lossy_serializer_rejected() {
    let mut a = setup();
    a.seed(json!({"old":1}));
    a.backend.lossy = true;
    a.fail(
        EDIT,
        json!({"description":"new"}),
        5064,
        "profile_configuration_failed",
    );
    assert_eq!(a.doc(), json!({"old":1}));
}
#[test]
fn revocation_cleans_staging_file() {
    let mut a = setup();
    a.seed(json!({"old":1}));
    a.backend.revoke = 4;
    a.denied(EDIT, json!({"description":"new"}));
    assert_eq!(a.doc(), json!({"old":1}));
    a.no_temp();
}
#[cfg(unix)]
#[test]
fn symlinked_soul_never_followed() {
    let mut a = setup();
    let private = a.dir.join("private");
    fs::write(&private, "untouched").unwrap();
    std::os::unix::fs::symlink(&private, a.path("SOUL.md")).unwrap();
    a.fail(INFO, json!({}), 5063, "profile_description_failed");
    a.fail(
        EDIT,
        json!({"soul":"new"}),
        5064,
        "profile_configuration_failed",
    );
    assert_eq!(fs::read_to_string(private).unwrap(), "untouched");
}
