#[path = "transfer/skill_tree.rs"]
pub mod tree;
use tree::*;

fn check(case: &str, plugin: bool) {
    let dir = Tree::default();
    let path = if plugin {
        "plugins/sample"
    } else {
        "skills/sample"
    };
    let name = "check_doc";
    let key = if plugin {
        "addon:check_doc"
    } else {
        "check-doc"
    };
    let qualified = if plugin { "Addon:check_doc" } else { name };
    let meta = match case {
        "os" => "platforms: [wrong-os]",
        "missing_app" | "app" => "requires_apps: [viewer]",
        "docker" | "container" => "environments: [docker]",
        _ => "",
    };
    let desc = if case == "fallback" {
        ""
    } else {
        "full description. with details"
    };
    dir.write(path, name, desc, meta, "sample body");
    let mut input = dir.inputs();
    match case {
        "disable" => {
            input.availability.disabled.insert(name.into());
        }
        "revoke" => {
            input.availability.revoked.insert(name.into());
        }
        "qualified_disable" => {
            input.availability.disabled.insert(qualified.into());
        }
        "qualified_revoke" => {
            input.availability.revoked.insert(qualified.into());
        }
        "plugin_off" => {
            input.disabled_plugins.insert("Addon".into());
        }
        "reserve" => {
            input.reserved.insert(key.into());
        }
        "native" => input.interactive = false,
        "app" => {
            input.availability.apps.insert("viewer".into());
        }
        "container" => {
            input.availability.environments.insert("docker".into());
        }
        "removed" => fs::remove_dir_all(dir.0.join(path)).unwrap(),
        "invalid_plugin" => {
            let root = input.plugins.remove("Addon").unwrap();
            input.plugins.insert("bad/name".into(), root);
        }
        _ => (),
    }
    let index = SkillIndex::scan(&input).unwrap();
    let blocked = matches!(
        case,
        "disable"
            | "revoke"
            | "qualified_disable"
            | "qualified_revoke"
            | "reserve"
            | "removed"
            | "os"
            | "missing_app"
            | "docker"
    ) || plugin && matches!(case, "native" | "invalid_plugin" | "plugin_off");
    let snapshot = index.snapshot();
    if blocked {
        assert!(snapshot.is_empty(), "{snapshot:?}");
        assert!(index.resolve(key).is_none());
        assert!(index.invoke(&format!("/{key}"), None).is_none());
        return;
    }
    assert_eq!(snapshot.len(), 1);
    if case == "fallback" {
        assert!(snapshot[key].contains(qualified))
    } else {
        assert_eq!(snapshot[key], desc)
    }
    assert_eq!(index.entries().next().unwrap().2, plugin);
    let line = format!("/{} 指示", key.to_uppercase());
    assert_eq!(
        index.resolve(&key.to_uppercase()),
        Some(format!("/{key}").as_str())
    );
    let result = index.invoke(&line, None).unwrap();
    assert_eq!(result.loaded, [qualified]);
    assert!(result.message.ends_with("指示"));
    assert!(!result.stable_prefix.unwrap().contains("指示"));
    match case {
        "edit" => {
            dir.write(path, name, "updated", "", "new body");
            assert!(index.invoke(&line, None).is_none());
            let next = SkillIndex::scan(&input).unwrap();
            assert_eq!(next.snapshot()[key], "updated");
            assert!(next
                .invoke(&line, None)
                .unwrap()
                .message
                .contains("new body"))
        }
        "deleted" => {
            fs::remove_dir_all(dir.0.join(path)).unwrap();
            assert!(index.invoke(&line, None).is_none());
        }
        "unknown" | "duplicate" => {
            let tail = if case == "duplicate" {
                format!("/{key} tail")
            } else {
                "/unknown tail".into()
            };
            let result = index.invoke(&format!("/{key} {tail}"), None).unwrap();
            assert_eq!(result.loaded.len(), 1);
            assert!(result.message.ends_with(&tail))
        }
        _ => (),
    }
}
macro_rules! variants{
 ($($case:ident),*)=>{$(
    mod $case{
       #[test]fn disk(){super::check(stringify!($case),false)}
       #[test]fn plugin(){super::check(stringify!($case),true)}
    }
 )*}
}
variants!(
    disable,
    revoke,
    qualified_disable,
    qualified_revoke,
    plugin_off,
    reserve,
    native,
    app,
    container,
    removed,
    invalid_plugin,
    os,
    missing_app,
    docker,
    fallback,
    edit,
    deleted,
    unknown,
    duplicate,
    normal
);

#[test]
fn stacked_commands_mix_sources_and_limit_to_five() {
    let d = Tree::default();
    for k in ["alpha", "beta", "delta", "gamma"] {
        d.add(&format!("skills/{k}"), k)
    }
    for k in ["hello_world", "hello-world"] {
        d.add(&format!("plugins/{k}"), k)
    }
    let index = SkillIndex::scan(&d.inputs()).unwrap();
    let loaded = index
        .invoke(
            "/alpha /addon:hello_world /beta /addon:hello-world /delta /gamma user text",
            Some("current"),
        )
        .unwrap();
    assert_eq!(
        loaded.loaded,
        [
            "alpha",
            "Addon:hello_world",
            "beta",
            "Addon:hello-world",
            "delta"
        ]
    );
    assert!(loaded.message.ends_with("/gamma user text"));
    assert_eq!(loaded.message.matches("current").count(), 5);
}
#[test]
fn trusted_project_changes_precedence_without_ambient_lookup() {
    let d = Tree::default();
    let mut input = d.inputs();
    d.write("skills/a", "demo", "local", "", "local data");
    d.write(
        "repo/.agents/skills/a",
        "demo",
        "project",
        "",
        "project data",
    );
    let project = d.project();
    input.roots.cwd = Some(project.clone());
    assert_eq!(
        SkillIndex::scan(&input).unwrap().snapshot()["demo"],
        "local"
    );
    input.roots.trusted_projects.insert(project);
    let updated = SkillIndex::scan(&input).unwrap();
    assert_eq!(updated.snapshot()["demo"], "project");
    assert!(updated
        .invoke("/demo", None)
        .unwrap()
        .message
        .contains("project data"))
}
#[test]
fn reserved_command_and_slug_collision() {
    let d = Tree::default();
    for (name, path) in [
        ("help", "a"),
        ("one_two", "b"),
        ("one-two", "c"),
        ("mine", "d"),
    ] {
        d.add(&format!("skills/{path}"), name)
    }
    let mut input = d.inputs();
    input.reserved.insert("mine".into());
    let index = SkillIndex::scan(&input).unwrap();
    assert_eq!(index.snapshot().len(), 1);
    assert_eq!(index.invoke("/one_two", None).unwrap().loaded, ["one_two"]);
}
#[test]
fn no_plugin_root_probe_for_native_or_disabled() {
    let d = Tree::default();
    let mut input = d.inputs();
    input.plugins.insert("Addon".into(), "relative".into());
    assert!(SkillIndex::scan(&input).is_err());
    input.interactive = false;
    assert!(SkillIndex::scan(&input).is_ok());
    input.interactive = true;
    input.disabled_plugins.insert("Addon".into());
    assert!(SkillIndex::scan(&input).is_ok());
}
