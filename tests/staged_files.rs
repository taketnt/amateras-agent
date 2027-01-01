#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::{
    staged_uploads::*, web_upload_limit::WEBAPP_ATTACHMENT_MAX_BYTES as MAX,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use temp::Temp;
fn named(t: &Temp) -> PathBuf {
    let home = t.0.join("profiles/work");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("config.yaml"), b"{}").unwrap();
    home
}
fn remove(t: &Temp) {
    let dir = t.0.join("profiles/.deleted");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("work"), "deleted").unwrap()
}
fn stage(home: &Path) -> PathBuf {
    publish_staged_upload(home, "test.txt", &b"abc"[..])
        .unwrap()
        .0
}
fn descriptor(home: &Path) -> Value {
    staged_upload_descriptor(&stage(home), home, Some("machine")).unwrap()
}

mod filenames {
    use super::*;
    #[test]
    fn blank() {
        assert_eq!(safe_filename(""), "attachment")
    }
    #[test]
    fn dot() {
        assert_eq!(safe_filename("."), "attachment")
    }
    #[test]
    fn parent() {
        assert_eq!(safe_filename(".."), "attachment")
    }
    #[test]
    fn simple() {
        assert_eq!(safe_filename("a.txt"), "a.txt")
    }
    #[test]
    fn directory() {
        assert_eq!(safe_filename("../../nested/a.md"), "a.md")
    }
    #[test]
    fn windows() {
        assert_eq!(safe_filename("C:\\path\\a.txt"), "a.txt")
    }
    #[test]
    fn multiple() {
        assert_eq!(safe_filename("a.b.c"), "a.b.c")
    }
    #[test]
    fn unicode() {
        assert_eq!(safe_filename("日本語.txt"), "attachment.txt")
    }
    #[test]
    fn inline() {
        assert_eq!(safe_filename("a東京b.txt"), "a-b.txt")
    }
    #[test]
    fn symbols() {
        assert_eq!(safe_filename("a@?#b.txt"), "a-b.txt")
    }
    #[test]
    fn prefix() {
        assert_eq!(safe_filename("...hello.txt"), "hello.txt")
    }
    #[test]
    fn hidden() {
        assert_eq!(safe_filename(".env"), "env")
    }
    #[test]
    fn underscore() {
        assert_eq!(safe_filename("_"), "_")
    }
    #[test]
    fn dash() {
        assert_eq!(safe_filename("--.txt"), "attachment.txt")
    }
    #[test]
    fn suffix() {
        assert_eq!(safe_filename("name.---"), "name")
    }
    #[test]
    fn bad_ext() {
        assert_eq!(safe_filename("some.東京"), "some")
    }
    #[test]
    fn trailing() {
        assert_eq!(safe_filename("name."), "name")
    }
    #[test]
    fn with_space() {
        assert_eq!(safe_filename("my new note.pdf"), "my-new-note.pdf")
    }
    #[test]
    fn slash() {
        assert_eq!(safe_filename("a/"), "attachment")
    }
    #[test]
    fn mixed() {
        assert_eq!(safe_filename("--_name--.py"), "_name.py")
    }
    #[test]
    fn adjacent() {
        assert_eq!(safe_filename("a -- b"), "a----b")
    }
    #[test]
    fn vertical() {
        assert_eq!(safe_filename("a\nb.txt"), "a-b.txt")
    }
    #[test]
    fn long_stem() {
        assert_eq!(
            safe_filename(&format!("{}.txt", "z".repeat(250))),
            format!("{}.txt", "z".repeat(116))
        )
    }
    #[test]
    fn long_ext() {
        assert_eq!(
            safe_filename(&format!("ab.{}", "x".repeat(140))),
            format!("a.{}", "x".repeat(118))
        )
    }
    #[test]
    fn clip() {
        assert_eq!(media_stem("___", true), "clip")
    }
    #[test]
    fn image() {
        assert_eq!(media_stem("___", false), "pasted-image")
    }
    #[test]
    fn image_name() {
        assert_eq!(media_stem("...a ## b..", false), "a_b")
    }
    #[test]
    fn bounded() {
        assert_eq!(media_stem(&"A".repeat(200), true).len(), 180)
    }
}

mod homes {
    use super::*;
    #[test]
    fn base() {
        let t = Temp::new();
        assert_eq!(live_home(&t.0).unwrap(), t.0.canonicalize().unwrap())
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let h = t.0.join("missing");
        assert_eq!(publish_staged_upload(&h, "x", &b"x"[..]), Err(404));
        assert!(!h.exists())
    }
    #[test]
    fn relative() {
        let t = Temp::new();
        assert_eq!(live_home(Path::new("x")), Err(403));
        assert!(t.0.exists())
    }
    #[test]
    fn shell() {
        let t = Temp::new();
        let home = t.0.join("profiles/a");
        fs::create_dir_all(&home).unwrap();
        assert_eq!(live_home(&home), Err(404))
    }
    #[test]
    fn deleted() {
        let t = Temp::new();
        let h = named(&t);
        remove(&t);
        assert_eq!(live_home(&h), Err(404))
    }
    #[test]
    fn deleted_media() {
        let t = Temp::new();
        let h = named(&t);
        remove(&t);
        assert_eq!(publish_chat_media(&h, "x", ".png", false, b""), Err(404));
        assert!(!h.join("images").exists())
    }
    #[test]
    fn deleted_file() {
        let t = Temp::new();
        let h = named(&t);
        remove(&t);
        assert_eq!(publish_staged_upload(&h, "x", &b"x"[..]), Err(404));
        assert!(!h.join("uploads").exists())
    }
    #[test]
    fn removed() {
        let t = Temp::new();
        let h = named(&t);
        fs::remove_dir_all(&h).unwrap();
        assert_eq!(live_home(&h), Err(404));
        assert!(!h.exists())
    }
    #[test]
    fn live() {
        let t = Temp::new();
        let h = named(&t);
        assert!(stage(&h).starts_with(h.join("uploads")))
    }
    #[test]
    fn blocked() {
        let t = Temp::new();
        fs::write(t.0.join("uploads"), b"keep").unwrap();
        assert_eq!(publish_staged_upload(&t.0, "x", &b"x"[..]), Err(403))
    }
    #[test]
    fn stale_receipt() {
        let t = Temp::new();
        let h = named(&t);
        let d = descriptor(&h);
        remove(&t);
        assert_eq!(open_receipt(&d, "machine", &[h]).unwrap_err(), 404)
    }
    #[test]
    fn lost_identity() {
        let t = Temp::new();
        let h = named(&t);
        let p = stage(&h);
        fs::remove_file(h.join("config.yaml")).unwrap();
        assert!(!is_staged_upload(&h, &p))
    }
}

mod stage_files {
    use super::*;
    #[test]
    fn unique() {
        let t = Temp::new();
        assert_ne!(stage(&t.0), stage(&t.0))
    }
    #[test]
    fn name() {
        let t = Temp::new();
        let p = stage(&t.0);
        let f = p.file_name().unwrap().to_str().unwrap();
        assert!(f.starts_with("web-"));
        assert!(f.ends_with("-test.txt"));
        assert_eq!(f.len(), 29);
        assert!(f[4..20].bytes().all(|b| b.is_ascii_hexdigit()))
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let (p, n) = publish_staged_upload(&t.0, "", io::empty()).unwrap();
        assert_eq!(n, 0);
        assert_eq!(p.metadata().unwrap().len(), 0)
    }
    #[test]
    fn actual() {
        let t = Temp::new();
        let p = stage(&t.0);
        assert_eq!(fs::read(p).unwrap(), b"abc")
    }
    #[test]
    fn large() {
        let t = Temp::new();
        let (p, n) = publish_staged_upload(&t.0, "file", io::repeat(1).take(MAX as u64)).unwrap();
        assert_eq!(n, MAX as u64);
        assert_eq!(p.metadata().unwrap().len(), n)
    }
    #[test]
    fn too_large() {
        let t = Temp::new();
        assert_eq!(publish_staged_upload(&t.0, "x", io::repeat(1)), Err(413));
        assert_eq!(t.0.join("uploads").read_dir().unwrap().count(), 0)
    }
    #[test]
    fn old() {
        let t = Temp::new();
        let p = stage(&t.0);
        fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        stage(&t.0);
        assert!(!p.exists())
    }
    #[test]
    fn other() {
        let t = Temp::new();
        let p = stage(&t.0);
        let q = p.with_file_name("manual");
        fs::rename(&p, &q).unwrap();
        fs::File::options()
            .write(true)
            .open(&q)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        stage(&t.0);
        assert!(q.exists())
    }
    #[test]
    fn recent() {
        let t = Temp::new();
        let p = stage(&t.0);
        stage(&t.0);
        assert!(p.exists())
    }
    #[test]
    fn directory() {
        let t = Temp::new();
        let p = t.0.join("uploads/web-folder");
        fs::create_dir_all(&p).unwrap();
        stage(&t.0);
        assert!(p.is_dir())
    }
    #[test]
    fn image() {
        let t = Temp::new();
        let p = publish_chat_media(&t.0, "photo", ".png", false, b"png").unwrap();
        assert!(p.starts_with(t.0.join("images")));
        assert!(p.to_str().unwrap().ends_with("_photo.png"));
        assert_eq!(fs::read(p).unwrap(), b"png")
    }
    #[test]
    fn clip() {
        let t = Temp::new();
        let p = publish_chat_media(&t.0, "file a", ".mp3", true, b"a").unwrap();
        assert!(p.to_str().unwrap().ends_with("_file_a.mp3"))
    }
    #[test]
    fn bad_ext() {
        let t = Temp::new();
        assert_eq!(publish_chat_media(&t.0, "x", "foo", false, b""), Err(400))
    }
    #[test]
    fn slash() {
        let t = Temp::new();
        assert_eq!(publish_chat_media(&t.0, "x", ".a/b", false, b""), Err(400))
    }
    #[test]
    fn double() {
        let t = Temp::new();
        assert_eq!(publish_chat_media(&t.0, "x", ".a.b", false, b""), Err(400))
    }
    #[test]
    fn empty_ext() {
        let t = Temp::new();
        assert_eq!(publish_chat_media(&t.0, "x", ".", false, b""), Err(400))
    }
    #[test]
    fn unicode() {
        let t = Temp::new();
        assert_eq!(publish_chat_media(&t.0, "x", ".東京", false, b""), Err(400))
    }
    #[test]
    fn long() {
        let t = Temp::new();
        assert_eq!(
            publish_chat_media(&t.0, "x", ".0000000000", false, b""),
            Err(400)
        )
    }
}

mod receipt {
    use super::*;
    #[test]
    fn id() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        assert_eq!(d["install_id"], "machine");
        assert_eq!(d["profile_home"], json!(t.0))
    }
    #[test]
    fn parse() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (h, p) = parse_staged_upload(&d, "machine").unwrap();
        assert_eq!(h, t.0);
        assert!(is_staged_upload(h, p))
    }
    #[test]
    fn other() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        assert_eq!(
            open_receipt(&d, "other", std::slice::from_ref(&t.0)).unwrap_err(),
            403
        )
    }
    #[test]
    fn denied() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        assert_eq!(open_receipt(&d, "machine", &[]).unwrap_err(), 403)
    }
    #[test]
    fn read() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (p, mut f) = open_receipt(&d, "machine", std::slice::from_ref(&t.0)).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        assert_eq!(b, b"abc");
        assert_eq!(d["path"], json!(p))
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        fs::remove_file(p).unwrap();
        assert_eq!(resolve_staged_upload(&t.0, p), Err(404))
    }
    #[test]
    fn size() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_len(MAX as u64 + 1)
            .unwrap();
        assert_eq!(resolve_staged_upload(&t.0, p), Err(413))
    }
    #[test]
    fn hardlink() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        fs::hard_link(p, t.0.join("other")).unwrap();
        assert_eq!(resolve_staged_upload(&t.0, p), Err(403))
    }
    #[test]
    fn outside() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        let new = t.0.join("web-fake");
        fs::rename(p, &new).unwrap();
        assert_eq!(resolve_staged_upload(&t.0, &new), Err(403))
    }
    #[test]
    fn prefix() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        let new = p.with_file_name("other");
        fs::rename(p, &new).unwrap();
        assert_eq!(resolve_staged_upload(&t.0, &new), Err(403))
    }
    #[test]
    fn wrong_home() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let h = named(&t);
        let (_, p) = parse_staged_upload(&d, "machine").unwrap();
        stage(&h);
        assert!(!is_staged_upload(&h, p))
    }
    #[test]
    fn no_home() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["profile_home"] = json!(null);
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn blank_home() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["profile_home"] = json!("");
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn no_path() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["path"] = json!(null);
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn blank_path() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["path"] = json!("");
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn path_number() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["path"] = json!(3);
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn non_string() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["profile_home"] = json!(false);
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(400))
    }
    #[test]
    fn invalid_id() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["install_id"] = json!(1);
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(403))
    }
    #[test]
    fn blank_id() {
        let t = Temp::new();
        let d = descriptor(&t.0);
        let mut bad = d;
        bad["install_id"] = json!("");
        assert_eq!(parse_staged_upload(&bad, "machine"), Err(403))
    }
}
#[test]
fn no_install() {
    let t = Temp::new();
    let path = stage(&t.0);
    for id in [None, Some(""), Some(" ")] {
        assert!(staged_upload_descriptor(&path, &t.0, id).is_none())
    }
}
#[test]
fn invalid_object() {
    assert_eq!(parse_staged_upload(&json!([]), "x"), Err(400))
}
#[test]
fn deleted_during_read() {
    struct Retire<'a>(&'a Temp);
    impl Read for Retire<'_> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            remove(self.0);
            Ok(0)
        }
    }
    let t = Temp::new();
    let h = named(&t);
    assert_eq!(publish_staged_upload(&h, "test", Retire(&t)), Err(404));
    assert_eq!(h.join("uploads").read_dir().unwrap().count(), 0)
}
#[test]
fn partial_failure() {
    struct Fail(bool);
    impl Read for Fail {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("read"));
            }
            self.0 = true;
            b[0] = 1;
            Ok(1)
        }
    }
    let t = Temp::new();
    assert_eq!(publish_staged_upload(&t.0, "test", Fail(false)), Err(500));
    assert_eq!(t.0.join("uploads").read_dir().unwrap().count(), 0)
}
#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    #[test]
    fn modes() {
        let t = Temp::new();
        let p = stage(&t.0);
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            p.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777,
            0o700
        )
    }
    #[test]
    fn media_mode() {
        let t = Temp::new();
        let p = publish_chat_media(&t.0, "a", ".png", false, b"a").unwrap();
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600)
    }
    #[test]
    fn linked_home() {
        let t = Temp::new();
        let p = t.0.join("link");
        symlink(&t.0, &p).unwrap();
        assert_eq!(live_home(&p), Err(403))
    }
    #[test]
    fn linked_root() {
        let t = Temp::new();
        symlink(&t.0, t.0.join("uploads")).unwrap();
        assert_eq!(publish_staged_upload(&t.0, "x", io::empty()), Err(403))
    }
    #[test]
    fn linked_file() {
        let t = Temp::new();
        let p = stage(&t.0);
        let q = p.with_file_name("web-link");
        symlink(p, &q).unwrap();
        assert_eq!(resolve_staged_upload(&t.0, &q), Err(403))
    }
}
