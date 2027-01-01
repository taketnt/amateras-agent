#[path = "transfer/desktop_profiles.rs"]
mod support;
#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::desktop_plugin_halves::{INSTALL_ORIGIN, PACKAGE_MARKER};
use serde_json::{json, Value};
use std::fs;
use support::*;

use amateras_agent::hermes_cli::desktop_plugin_halves::{DesktopProfiles, TREE_MAX_BYTES};

fn marker(f: &Setup) -> Value {
    serde_json::from_slice(&fs::read(f.app.join("demo").join(PACKAGE_MARKER)).unwrap()).unwrap()
}
fn unchanged(f: &Setup) {
    assert_eq!(
        f.host.reconcile().unwrap(),
        json!({"touched":[],"refused":[]})
    );
}
#[test]
fn shared_copy_follows_explicit_choice() {
    let f = setup();
    f.package("beta", "demo", "2");
    f.package("default", "demo", "1");
    let target = f.app.join("demo");
    assert_eq!(
        f.host.reconcile().unwrap(),
        json!({"touched":[target],"refused":[]})
    );
    assert_eq!(f.read("demo"), "1");
    assert_eq!(
        f.host.adopt("beta", "demo").unwrap(),
        json!({"published":[target],"refused":[]})
    );
    assert_eq!(
        f.host.adopt("beta", "demo").unwrap()["published"],
        json!([])
    );
    f.package("default", "demo", "3");
    unchanged(&f);
    assert_eq!(f.read("demo"), "2");
    f.package("beta", "demo", "4");
    f.host.reconcile().unwrap();
    assert_eq!(f.read("demo"), "4");
}

#[test]
fn fallback_then_prune() {
    let f = setup();
    let first = f.package("default", "demo", "one");
    let second = f.package("alpha", "demo", "two");
    f.host.reconcile().unwrap();
    fs::remove_dir_all(first).unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(f.read("demo"), "two");
    fs::remove_file(second.join("plugin.js")).unwrap();
    assert_eq!(
        f.host.reconcile().unwrap()["touched"],
        json!([f.app.join("demo")])
    );
    assert!(!f.app.join("demo").exists());
    unchanged(&f);
}

#[test]
fn multiple_swaps_and_removals_share_lock() {
    let f = setup();
    for version in ["one", "two", "three"] {
        for name in ["a", "b", "c"] {
            f.package("default", name, version);
        }
        assert_eq!(
            f.host.reconcile().unwrap()["touched"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        for name in ["a", "b", "c"] {
            assert_eq!(f.read(name), version);
        }
    }
    fs::remove_dir_all(f.home.join("plugins")).unwrap();
    assert_eq!(
        f.host.reconcile().unwrap()["touched"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(fs::read_dir(f.app).unwrap().count(), 0);
}

#[test]
fn refused_first_source_leaves_name_available() {
    let f = setup();
    let p = f.package("default", "demo", "one");
    fs::write(p.join(PACKAGE_MARKER), "{}").unwrap();
    f.package("beta", "demo", "two");
    let report = f.host.reconcile().unwrap();
    assert_eq!(report["refused"], json!([]));
    assert_eq!(f.read("demo"), "two");
    fs::remove_file(p.join(PACKAGE_MARKER)).unwrap();
    unchanged(&f);
}

#[test]
fn broken_followed_copy_is_held() {
    let f = setup();
    f.package("default", "demo", "one");
    let p = f.package("beta", "demo", "two");
    f.host.adopt("beta", "demo").unwrap();
    fs::write(p.join(INSTALL_ORIGIN), "{}").unwrap();
    f.package("default", "other", "ok");
    let report = f.host.reconcile().unwrap();
    assert_eq!(report["refused"][0]["profile"], "beta");
    assert_eq!(report["touched"], json!([f.app.join("other")]));
    assert_eq!(f.read("demo"), "two");
}

#[test]
fn nested_layout_ignores_unrelated_agent_payload() {
    let f = setup();
    let p = f.package("default", "demo/desktop", "nested");
    fs::write(p.parent().unwrap().join("private.txt"), "agent").unwrap();
    fs::create_dir(p.join("empty")).unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(marker(&f)["source"], json!(p));
    let target = f.app.join("demo");
    assert!(!target.join("private.txt").exists());
    assert!(target.join("empty").is_dir());
    fs::write(p.join("main.css"), "style").unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(
        fs::read_to_string(target.join("main.css")).unwrap(),
        "style"
    );
    f.package("default", "demo", "root");
    f.host.reconcile().unwrap();
    assert_eq!(f.read("demo"), "root");
}

#[test]
fn root_skip_and_catalog() {
    let f = setup();
    let p = f.package("default", "demo", "one");
    for name in [".git", "__pycache__"] {
        fs::create_dir(p.join(name)).unwrap();
    }
    fs::write(
        p.join(".hermes-catalog.json"),
        "\u{feff}{\"repo\":\"a/b\",\"catalog_name\":\"demo\",\"sha\":\"abc\"}",
    )
    .unwrap();
    f.host.reconcile().unwrap();
    let m = marker(&f);
    assert_eq!(m["catalogName"], "demo");
    assert_eq!(m["repo"], "a/b");
    assert_eq!(m["sha"], "abc");
    for name in [".git", "__pycache__"] {
        assert!(!f.app.join("demo").join(name).exists());
    }
}

#[test]
fn manifest_scalar_keeps_spelling() {
    let f = setup();
    let p = f.package("default", "demo/desktop", "one");
    let root = p.parent().unwrap();
    fs::write(root.join("plugin.json"), r#"{"version":"third"}"#).unwrap();
    fs::write(root.join("plugin.yml"), "version: second").unwrap();
    let manifest = root.join("plugin.yaml");
    fs::write(
        &manifest,
        "\u{feff}config:\n  version: other\nversion: 1.10 # release",
    )
    .unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(marker(&f)["version"], "1.10");
    fs::write(&manifest, "version: [").unwrap();
    f.host.reconcile().unwrap();
    assert!(marker(&f)["version"].is_null());
    fs::remove_file(manifest).unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(marker(&f)["version"], "second");
    fs::remove_file(root.join("plugin.yml")).unwrap();
    f.host.reconcile().unwrap();
    assert_eq!(marker(&f)["version"], "third");
}

#[test]
fn preserve_unmanaged_and_standalone() {
    let f = setup();
    for name in ["different", "extra", "standalone", "same"] {
        f.package("default", name, "managed");
        let target = f.app.join(name);
        fs::create_dir(&target).unwrap();
        fs::write(
            target.join("plugin.js"),
            if name == "different" {
                "mine"
            } else {
                "managed"
            },
        )
        .unwrap();
        if name == "extra" {
            fs::write(target.join("private"), "save").unwrap();
        }
        if name == "standalone" {
            fs::write(target.join(INSTALL_ORIGIN), "{}").unwrap();
        }
    }
    assert_eq!(
        f.host.reconcile().unwrap()["touched"],
        json!([f.app.join("same")])
    );
    assert_eq!(f.read("different"), "mine");
    assert!(f.app.join("extra/private").exists());
    assert!(f.app.join("standalone").join(INSTALL_ORIGIN).exists());
    unchanged(&f);
}

#[test]
fn damaged_markers_do_not_authorize_removal() {
    let f = setup();
    f.package("default", "demo", "original");
    f.host.reconcile().unwrap();
    fs::remove_dir_all(f.home.join("plugins")).unwrap();
    for text in [
        "{",
        r#"{"package":"wrong","source":"/nowhere"}"#,
        r#"{"package":"demo","source":"/nowhere"}"#,
    ] {
        fs::write(f.app.join("demo").join(PACKAGE_MARKER), text).unwrap();
        f.host.reconcile().unwrap();
        assert_eq!(f.read("demo"), "original");
    }
}

#[test]
fn refused_oversize_does_not_block_other_packages() {
    let f = setup();
    let p = f.package("default", "bad", "one");
    fs::File::create(p.join("asset"))
        .unwrap()
        .set_len(TREE_MAX_BYTES + 1)
        .unwrap();
    f.package("default", "good", "ok");
    let report = f.host.reconcile().unwrap();
    assert_eq!(report["refused"][0]["name"], "bad");
    assert_eq!(f.read("good"), "ok");
    assert!(!f.app.join("bad").exists());
}

#[test]
fn overlapping_roots_are_invalid() {
    let f = setup();
    let p = f.package("default", "demo", "one");
    assert!(DesktopProfiles::new(&f.home, &p).is_err());
    assert!(DesktopProfiles::new(&f.app, &f.home).is_err());
    assert!(DesktopProfiles::new(&f.home, &f.home).is_err());
}
#[test]
fn writer_busy_leaves_lock_intact() {
    let f = setup();
    f.package("default", "demo", "one");
    let lock = f.app.join(".amateras-desktop-writer");
    fs::create_dir(&lock).unwrap();
    assert!(f.host.reconcile().is_err());
    assert!(f.host.adopt("default", "demo").is_err());
    assert!(lock.is_dir());
}
#[test]
fn reject_non_components() {
    let f = setup();
    for part in [
        "", ".", "..", "../demo", "a/b", "a\\b", " bad", "con", "x:", "a\n",
    ] {
        assert!(f.host.adopt("default", part).is_err());
        assert!(f.host.adopt(part, "demo").is_err());
    }
}

#[cfg(unix)]
#[test]
fn linked_source_or_destination_does_not_redirect() {
    use std::os::unix::fs::symlink;
    let f = setup();
    let p = f.package("default", "demo", "one");
    let outside = f.home.join("elsewhere");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, p.join("link")).unwrap();
    assert!(f.host.adopt("default", "demo").is_err());
    fs::remove_file(p.join("link")).unwrap();
    symlink(&outside, f.app.join("demo")).unwrap();
    assert!(f.host.adopt("default", "demo").is_err());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}

#[test]
fn deleted_profile_copy_is_removed() {
    let f = setup();
    f.package("beta", "demo", "two");
    f.host.reconcile().unwrap();
    fs::remove_dir_all(f.home.join("profiles/beta")).unwrap();
    assert_eq!(
        f.host.reconcile().unwrap()["touched"],
        json!([f.app.join("demo")])
    );
    assert!(!f.app.join("demo").exists());
}

#[test]
fn unknown_marker_cannot_authorize_replacement() {
    let f = setup();
    f.package("default", "demo", "original");
    f.host.reconcile().unwrap();
    fs::write(
        f.app.join("demo").join(PACKAGE_MARKER),
        json!({"package":"demo","source":f.home.join("private")}).to_string(),
    )
    .unwrap();
    f.package("default", "demo", "next");
    assert!(f.host.adopt("default", "demo").is_err());
    assert_eq!(f.host.reconcile().unwrap()["touched"], json!([]));
    assert_eq!(f.read("demo"), "original");
}

#[cfg(unix)]
#[test]
fn linked_profile_is_not_an_uninstall() {
    use std::os::unix::fs::symlink;
    let f = setup();
    f.package("beta", "demo", "two");
    f.host.reconcile().unwrap();
    let profile = f.home.join("profiles/beta");
    fs::remove_dir_all(&profile).unwrap();
    symlink(&f.home, profile).unwrap();
    f.package("default", "demo", "one");
    assert_eq!(f.host.reconcile().unwrap()["refused"][0]["profile"], "beta");
    assert_eq!(f.read("demo"), "two");
}
