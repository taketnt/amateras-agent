#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_editor.rs"]
pub mod support;
use client::{actor, link, rpc, Handler, Host};
use fixture::json;
use support::*;
#[test]
fn unmounted_is_not_generic() {
    for m in [GET, SET, EDIT, INFO] {
        let r = rpc(&mut link(), &mut Host::default(), m, json!({"name":"work"}));
        assert_eq!(r["error"]["message"], "unknown_method", "{r}");
    }
}
#[test]
fn missing_name() {
    let mut a = setup();
    for m in [GET, SET, INFO, EDIT] {
        a.fail(m, json!({"name":" "}), 4063, "name_required");
    }
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn reject_other_profile_before_lookup() {
    let mut a = setup();
    for name in ["other", "../work", "WORK", "/work", "work/sub"] {
        a.denied(GET, json!({"name":name}));
    }
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn foreign_actor_or_home() {
    let mut a = setup();
    a.backend.b.subject = "other".into();
    a.denied(GET, json!({}));
    a.backend.b.subject = "owner".into();
    a.backend.b.home = "relative".into();
    a.denied(SET, upload(PNG));
}
#[test]
fn missing_profile() {
    let mut a = setup();
    fs::remove_dir(a.path("")).unwrap();
    a.fail(GET, json!({}), 4064, "profile_not_found");
    assert!(!a.path("").exists());
}
#[test]
fn read_only() {
    let mut a = setup();
    let u = actor(&["read"]);
    let mut m = a.mount();
    for method in [GET, INFO] {
        assert!(m
            .profile_editor(&u, method, &json!({"name":"work"}))
            .is_ok());
    }
    for method in [SET, EDIT] {
        assert_eq!(
            m.profile_editor(&u, method, &json!({"name":"work"})),
            Err(Failure::Denied)
        );
    }
}
#[test]
fn disabled_writes() {
    let mut a = setup();
    a.backend.b.writable = false;
    a.denied(SET, upload(PNG));
    a.denied(EDIT, json!({"soul":"text"}));
    assert!(!a.path("assets").exists() && !a.path("SOUL.md").exists());
}
#[test]
fn no_asset_directory_for_missing_or_clear() {
    let mut a = setup();
    assert_eq!(a.ok(GET, json!({})), json!({"found":false}));
    assert_eq!(a.ok(SET, json!({"clear":true}))["removed"], 0);
    assert!(!a.path("assets").exists());
}
#[test]
fn unknown_assets_are_not_paths() {
    let mut a = setup();
    for field in ["../avatar", "logo", "avatar.png", "/tmp", "..", " "] {
        for m in [GET, SET] {
            a.fail(m, json!({"asset":field}), 4066, "unknown_asset");
        }
    }
    assert_eq!(a.backend.checks.get(), 0);
}
#[test]
fn supported_format_roundtrips() {
    let mut a = setup();
    for (ext, mime, bytes) in [
        ("png", "image/png", PNG),
        ("jpg", "image/jpeg", JPG),
        ("webp", "image/webp", WEBP),
    ] {
        let mut p = upload(bytes);
        p["asset"] = json!(" Avatar ");
        assert_eq!(
            a.ok(SET, p),
            json!({"ok":true,"size":bytes.len(),"asset":"avatar"})
        );
        assert_eq!(
            fs::read(a.path(&format!("assets/avatar.{ext}"))).unwrap(),
            bytes
        );
        assert_eq!(fs::read_dir(a.path("assets")).unwrap().count(), 1);
        assert_eq!(
            a.ok(GET, json!({})),
            json!({"found":true,"size":bytes.len(),"mime":mime,"data":format!("data:{mime};base64,{}",encode(bytes))})
        );
    }
    a.no_temp();
}
#[test]
fn mime_is_sniffed() {
    let mut a = setup();
    a.ok(
        SET,
        json!({"data":format!("data:image/webp;base64,{}",encode(JPG))}),
    );
    assert_eq!(a.ok(GET, json!({}))["mime"], "image/jpeg");
}
#[test]
fn missing_and_invalid_data() {
    let mut a = setup();
    a.fail(SET, json!({}), 4067, "data_required");
    for raw in [
        "@@==",
        "xxx",
        "a===",
        "YW Jj",
        "abc\n",
        "data:text/plain;base64,YWJj",
        "data:image/gif;base64,YWJj",
    ] {
        a.fail(SET, json!({"data":raw}), 4068, "invalid_base64");
    }
    assert!(!a.path("assets").exists());
}
#[test]
fn format_rejection_preserves_previous() {
    let mut a = setup();
    a.ok(SET, upload(JPG));
    for b in [
        b"GIF89a".as_slice(),
        b"BM",
        b"RIFF1234PNG",
        b"RIFF",
        b"\x89PNG",
        b"<svg/>",
    ] {
        a.fail(SET, upload(b), 4070, "unsupported_image");
    }
    assert_eq!(fs::read(a.path("assets/avatar.jpg")).unwrap(), JPG);
    a.no_temp();
}
#[test]
fn exact_limit_and_one_over() {
    let mut a = setup();
    let mut data = PNG.to_vec();
    data.resize(2_000_000, 0);
    assert_eq!(a.ok(SET, upload(&data))["size"], 2_000_000);
    data.push(1);
    a.fail(SET, upload(&data), 4069, "asset_too_large");
    assert_eq!(
        fs::metadata(a.path("assets/avatar.png")).unwrap().len(),
        2_000_000
    );
}
#[test]
fn oversize_file_not_returned() {
    let mut a = setup();
    a.ok(SET, upload(PNG));
    fs::OpenOptions::new()
        .write(true)
        .open(a.path("assets/avatar.png"))
        .unwrap()
        .set_len(2_000_001)
        .unwrap();
    a.fail(GET, json!({}), 4069, "asset_too_large");
}
#[test]
fn corrupted_disk_format() {
    let mut a = setup();
    a.ok(SET, upload(PNG));
    fs::write(a.path("assets/avatar.png"), JPG).unwrap();
    a.fail(GET, json!({}), 4070, "unsupported_image");
}
#[test]
fn clear_all_known_only() {
    let mut a = setup();
    a.ok(SET, upload(PNG));
    for (file, bytes) in [
        ("avatar.jpg", JPG),
        ("avatar.webp", WEBP),
        ("icon.png", PNG),
    ] {
        fs::write(a.path("assets").join(file), bytes).unwrap();
    }
    assert_eq!(a.ok(GET, json!({}))["mime"], "image/png");
    assert_eq!(
        a.ok(SET, json!({"clear":" YES ","data":"bad"}))["removed"],
        3
    );
    assert!(a.path("assets/icon.png").exists());
    assert_eq!(a.ok(GET, json!({}))["found"], false);
}
#[test]
fn string_false_does_not_clear() {
    let mut a = setup();
    let mut p = upload(PNG);
    p["clear"] = json!("false");
    a.ok(SET, p);
    assert!(a.path("assets/avatar.png").exists());
}
#[test]
fn stale_before_publish() {
    let mut a = setup();
    a.backend.revoke = 5;
    a.denied(SET, upload(PNG));
    assert!(!a.path("assets/avatar.png").exists());
    a.no_temp();
}
#[test]
fn stale_before_read_reply() {
    let mut a = setup();
    a.ok(SET, upload(PNG));
    a.backend.revoke = a.backend.checks.get() + 3;
    a.denied(GET, json!({}));
}
#[test]
fn bad_target_preflight() {
    let mut a = setup();
    a.ok(SET, upload(PNG));
    fs::create_dir(a.path("assets/avatar.jpg")).unwrap();
    a.fail(SET, json!({"clear":true}), 5065, "asset_write_failed");
    assert_eq!(fs::read(a.path("assets/avatar.png")).unwrap(), PNG);
}
#[cfg(unix)]
#[test]
fn linked_directory_rejected() {
    let mut a = setup();
    let outside = a.dir.join("other");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, a.path("assets")).unwrap();
    a.fail(SET, upload(PNG), 5065, "asset_write_failed");
    a.fail(GET, json!({}), 5066, "asset_read_failed");
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}
#[cfg(unix)]
#[test]
fn linked_avatar_rejected() {
    for hard in [false, true] {
        let mut a = setup();
        let outside = a.dir.join("unrelated");
        fs::write(&outside, PNG).unwrap();
        fs::create_dir(a.path("assets")).unwrap();
        let dst = a.path("assets/avatar.png");
        if hard {
            fs::hard_link(&outside, dst).unwrap();
        } else {
            std::os::unix::fs::symlink(&outside, dst).unwrap();
        }
        a.fail(SET, upload(JPG), 5065, "asset_write_failed");
        a.fail(GET, json!({}), 5066, "asset_read_failed");
        assert_eq!(fs::read(outside).unwrap(), PNG);
    }
}
