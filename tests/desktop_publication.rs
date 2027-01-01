#[path = "transfer/desktop_publication.rs"]
pub mod support;
#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::{
    desktop_plugin_halves::{INSTALL_ORIGIN, PACKAGE_MARKER, TREE_MAX_BYTES},
    desktop_plugin_install::{desktop_artifact, desktop_removal_plan, DesktopPublisher},
    plugins_admission::Publisher,
    plugins_cmd_install::PluginHost,
};
use serde_json::{json, Value};
use std::fs;
use support::*;
#[test]
fn real_trees_and_markers() {
    for paired in [false, true] {
        let f = Fixture::new(paired);
        for skip in [".git", "__pycache__"] {
            fs::create_dir(f.package.join(skip)).unwrap();
            fs::write(f.package.join(skip).join("private"), "PRIVATE").unwrap();
        }
        let mut approve = |_: &Value| true;
        let mut host = f.publisher(&mut approve);
        let p = f.plan(&host, false);
        assert!(host.authorize(&p));
        host.publish_explicit(&p).unwrap();
        let name = if paired { "exa" } else { "search" };
        let folder = f.root.join(name);
        assert_eq!(fs::read(folder.join("assets/logo")).unwrap(), [0, 1, 255]);
        assert!(folder.join("assets/empty").is_dir());
        for exclude in [
            ".git",
            "__pycache__",
            "plugin.yaml",
            "__init__.rs",
            "desktop",
        ] {
            assert!(!folder.join(exclude).exists())
        }
        assert_eq!(folder.join(PACKAGE_MARKER).exists(), paired);
        assert_eq!(folder.join(INSTALL_ORIGIN).exists(), !paired);
        let path = folder.join(if paired {
            PACKAGE_MARKER
        } else {
            INSTALL_ORIGIN
        });
        let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(doc["repo"], REPO);
        if paired {
            assert_eq!(doc["package"], "exa");
            assert!(doc["sourceMtimeMs"].is_number());
            assert_eq!(doc["source"], p["path"]);
        } else {
            assert_eq!(doc["catalogName"], "exa");
            assert_eq!(doc["sha"], "a".repeat(40));
        }
        let snap = host.snapshot().unwrap();
        assert_eq!(desktop_removal_plan(&snap, name, false).is_err(), paired);
        let remove = desktop_removal_plan(&snap, name, paired).unwrap();
        assert!(host.authorize(&remove));
        host.publish_explicit(&remove).unwrap();
        assert!(!folder.exists());
        assert!(f.package.is_dir());
        assert_eq!(f.root.read_dir().unwrap().count(), 0);
    }
}
#[test]
fn adoption_preserves_user_files() {
    let f = Fixture::new(false);
    let target = f.existing("new");
    let mut yes = |_: &Value| true;
    let mut host = f.publisher(&mut yes);
    let p = f.plan(&host, false);
    assert_eq!(p["adopt_only"], true);
    assert!(host.authorize(&p));
    host.publish_explicit(&p).unwrap();
    assert!(target.join(INSTALL_ORIGIN).is_file());
    assert_eq!(fs::read(target.join("user-data")).unwrap(), b"retain");
    assert!(!target.join("assets").exists());
}
#[test]
fn root_precedes_nested() {
    let f = Fixture::new(true);
    fs::write(f.package.join("plugin.js"), "root").unwrap();
    let mut yes = |_: &Value| true;
    let mut host = f.publisher(&mut yes);
    let p = f.plan(&host, false);
    assert_eq!(p["layout"], "");
    assert!(host.authorize(&p));
    host.publish_explicit(&p).unwrap();
    let target = f.root.join("exa");
    assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"root");
    assert_eq!(fs::read(target.join("desktop/plugin.js")).unwrap(), b"new");
}
#[test]
fn force_replaces_only_matching_tree() {
    let f = Fixture::new(false);
    let target = f.existing("old");
    let mut yes = |_: &Value| true;
    let mut host = f.publisher(&mut yes);
    let p = f.plan(&host, true);
    assert!(host.authorize(&p));
    host.publish_explicit(&p).unwrap();
    assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"new");
    assert!(!target.join("user-data").exists());
    assert_eq!(f.root.read_dir().unwrap().count(), 1);
    assert!(host.publish_explicit(&p).is_err());
}
fn reject(mode: &str) {
    let f = Fixture::new(false);
    let target = f.existing("old");
    let mut approve = |_: &Value| mode != "denied";
    let mut host = f.publisher(&mut approve);
    let mut plan = f.plan(&host, true);
    let original = plan.clone();
    if mode != "unapproved" {
        assert_eq!(host.authorize(&plan), mode != "denied")
    }
    match mode {
        "source" => fs::write(f.package.join("assets/logo"), [1, 1, 2]).unwrap(),
        "target" => fs::write(target.join("user-data"), "changed").unwrap(),
        "busy" => fs::create_dir(f.root.join(".amateras-desktop-writer")).unwrap(),
        "unapproved" | "denied" => {}
        _ => plan[mode] = json!("forged"),
    }
    assert!(host.publish_explicit(&plan).is_err());
    assert!(host.publish_explicit(&original).is_err());
    if plan != original {
        assert!(!host.authorize(&plan))
    }
    assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"old");
    assert_eq!(
        fs::read_to_string(target.join("user-data")).unwrap(),
        if mode == "target" {
            "changed"
        } else {
            "retain"
        }
    );
    assert_eq!(
        f.root.join(".amateras-desktop-writer").exists(),
        mode == "busy"
    );
}
macro_rules! cases {($($name:ident),*)=>{$(#[test]fn $name(){reject(stringify!($name))})*}}
cases!(
    source,
    target,
    busy,
    unapproved,
    denied,
    path,
    action,
    generation,
    name,
    expected_digest,
    digest,
    force,
    catalog_name,
    layout,
    package,
    desktop_digest,
    revision
);
#[test]
fn explicit_ownership_required() {
    let f = Fixture::new(false);
    let folder = f.existing("kept");
    let mut yes = |_: &Value| true;
    let host =
        DesktopPublisher::new(&f.root, Default::default(), &[], &[], "darwin", &mut yes).unwrap();
    let snapshot = host.snapshot().unwrap();
    assert_eq!(
        snapshot["desktop_installed"]["search"],
        json!({"owned":false})
    );
    assert!(desktop_removal_plan(&snapshot, "search", true).is_err());
    assert!(folder.is_dir());
}
#[test]
fn two_approvals_cannot_replace_an_unseen_target() {
    let f = Fixture::new(false);
    let mut first = |_: &Value| true;
    let mut second = |_: &Value| true;
    let mut a = f.publisher(&mut first);
    let mut b = f.publisher(&mut second);
    let p = f.plan(&a, false);
    assert!(a.authorize(&p) && b.authorize(&p));
    a.publish_explicit(&p).unwrap();
    assert!(b.publish_explicit(&p).is_err());
    assert_eq!(f.root.read_dir().unwrap().count(), 1);
}
#[test]
fn refuse_oversize_and_spoofed_files() {
    let f = Fixture::new(false);
    for name in [PACKAGE_MARKER, INSTALL_ORIGIN, ".HERMES-ORIGIN.JSON"] {
        let path = f.package.join(name);
        fs::write(&path, "{}").unwrap();
        assert!(desktop_artifact(&f.package).is_err());
        fs::remove_file(path).unwrap();
    }
    fs::File::create(f.package.join("large"))
        .unwrap()
        .set_len(TREE_MAX_BYTES + 1)
        .unwrap();
    assert!(desktop_artifact(&f.package).is_err());
}
#[cfg(unix)]
#[test]
fn links_are_not_regular_files() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new(false);
    let outside = f.existing("unrelated");
    let link = f.package.join("link");
    symlink(&outside, &link).unwrap();
    assert!(desktop_artifact(&f.package).is_err());
    fs::remove_file(&link).unwrap();
    fs::hard_link(outside.join("plugin.js"), &link).unwrap();
    assert!(desktop_artifact(&f.package).is_err());
    fs::remove_file(&link).unwrap();
    symlink(&outside, f.root.join("exa")).unwrap();
    let mut yes = |_: &Value| true;
    let host = f.publisher(&mut yes);
    assert!(desktop_removal_plan(&host.snapshot().unwrap(), "exa", true).is_err());
    assert_eq!(fs::read(outside.join("plugin.js")).unwrap(), b"unrelated")
}
