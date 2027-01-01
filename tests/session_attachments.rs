#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    hermes_cli::staged_uploads::{publish_staged_upload, staged_upload_descriptor},
    tui_gateway::prompt_attachments::*,
};
use serde_json::{json, Value};
use std::{fs, path::Path};
use temp::Temp;
fn source(path: &Path) -> Value {
    let (file, _) = publish_staged_upload(path, "doc.txt", &b"data"[..]).unwrap();
    staged_upload_descriptor(&file, path, Some("local")).unwrap()
}
fn session(t: &Temp) -> SessionFiles {
    SessionFiles::new(&t.0, &t.0).unwrap()
}

mod sanitize {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(sanitize_name(""), "attachment")
    }
    #[test]
    fn spaces() {
        assert_eq!(sanitize_name("  "), "attachment")
    }
    #[test]
    fn dots() {
        assert_eq!(sanitize_name("..."), "attachment")
    }
    #[test]
    fn start() {
        assert_eq!(sanitize_name(".hidden"), "hidden")
    }
    #[test]
    fn ext() {
        assert_eq!(sanitize_name("a.txt"), "a.txt")
    }
    #[test]
    fn slash() {
        assert_eq!(sanitize_name("/dir/a b"), "a b")
    }
    #[test]
    fn windows() {
        assert_eq!(sanitize_name("C:\\path\\a"), "a")
    }
    #[test]
    fn inner() {
        assert_eq!(sanitize_name("a..b"), "a..b")
    }
    #[test]
    fn trim() {
        assert_eq!(sanitize_name(" a.txt "), "a.txt")
    }
    #[test]
    fn control() {
        assert_eq!(sanitize_name("a\n\tb"), "a_b")
    }
    #[test]
    fn jp() {
        assert_eq!(sanitize_name("日本語.txt"), "日本語.txt")
    }
    #[test]
    fn bad() {
        assert_eq!(sanitize_name("../."), "attachment")
    }
}

mod refs {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(format_ref_value(""), "")
    }
    #[test]
    fn path() {
        assert_eq!(format_ref_value("dir/file.md"), "dir/file.md")
    }
    #[test]
    fn colon() {
        assert_eq!(format_ref_value("name:line"), "name:line")
    }
    #[test]
    fn range() {
        assert_eq!(format_ref_value("name:3-4x"), "name:3-4x")
    }
    #[test]
    fn extension() {
        assert_eq!(format_ref_value("abc.tar.gz"), "abc.tar.gz")
    }
    #[test]
    fn middle() {
        assert_eq!(format_ref_value("a,b"), "a,b")
    }
    #[test]
    fn unicode() {
        assert_eq!(format_ref_value("日本語.md"), "日本語.md")
    }
    #[test]
    fn fragment() {
        assert_eq!(format_ref_value("a#b"), "a#b")
    }
    #[test]
    fn dash() {
        assert_eq!(format_ref_value("a:1-"), "a:1-")
    }
    #[test]
    fn non_ascii() {
        assert_eq!(format_ref_value("a:一"), "a:一")
    }
    #[test]
    fn space() {
        assert_eq!(format_ref_value("a b"), "`a b`")
    }
    #[test]
    fn tab() {
        assert_eq!(format_ref_value("a\tb"), "`a\tb`")
    }
    #[test]
    fn line() {
        assert_eq!(format_ref_value("file:10"), "`file:10`")
    }
    #[test]
    fn range_end() {
        assert_eq!(format_ref_value("file:1-10"), "`file:1-10`")
    }
    #[test]
    fn comma() {
        assert_eq!(format_ref_value("a,"), "`a,`")
    }
    #[test]
    fn period() {
        assert_eq!(format_ref_value("a."), "`a.`")
    }
    #[test]
    fn semi() {
        assert_eq!(format_ref_value("a;"), "`a;`")
    }
    #[test]
    fn exclamation() {
        assert_eq!(format_ref_value("a!"), "`a!`")
    }
    #[test]
    fn question() {
        assert_eq!(format_ref_value("a?"), "`a?`")
    }
    #[test]
    fn left() {
        assert_eq!(format_ref_value("a("), "`a(`")
    }
    #[test]
    fn right() {
        assert_eq!(format_ref_value("a)"), "`a)`")
    }
    #[test]
    fn angle() {
        assert_eq!(format_ref_value("a<b>"), "`a<b>`")
    }
    #[test]
    fn brace() {
        assert_eq!(format_ref_value("a{}"), "`a{}`")
    }
    #[test]
    fn square() {
        assert_eq!(format_ref_value("[b]"), "`[b]`")
    }
    #[test]
    fn single() {
        assert_eq!(format_ref_value("a'b"), "`a'b`")
    }
    #[test]
    fn double() {
        assert_eq!(format_ref_value("a\"b"), "`a\"b`")
    }
    #[test]
    fn tick() {
        assert_eq!(format_ref_value("a`b"), "\"a`b\"")
    }
    #[test]
    fn two() {
        assert_eq!(format_ref_value("a`\"b"), "'a`\"b'")
    }
    #[test]
    fn three() {
        assert_eq!(format_ref_value("a`'\"b"), "a`'\"b")
    }
}

mod inline_data {
    use super::*;
    #[test]
    fn raw() {
        assert_eq!(decode_inline("YWJj", Some(3)).unwrap(), b"abc")
    }
    #[test]
    fn split() {
        assert_eq!(decode_inline(" Y W\tJ\nj ", Some(3)).unwrap(), b"abc")
    }
    #[test]
    fn wrapped() {
        assert_eq!(decode_inline("data:;base64,YWJj", Some(3)).unwrap(), b"abc")
    }
    #[test]
    fn mime() {
        assert_eq!(
            decode_inline("data:text/plain;base64,YWJj", Some(3)).unwrap(),
            b"abc"
        )
    }
    #[test]
    fn params() {
        assert_eq!(
            decode_inline("data:text/plain;charset=utf-8;base64,YWJj", Some(3)).unwrap(),
            b"abc"
        )
    }
    #[test]
    fn multiple() {
        assert_eq!(
            decode_inline("data:application/xml;a=1;v=2;base64,YWJj", Some(3)).unwrap(),
            b"abc"
        )
    }
    #[test]
    fn case() {
        assert_eq!(
            decode_inline("DATA:TEXT/PLAIN;BASE64,YWJj", Some(3)).unwrap(),
            b"abc"
        )
    }
    #[test]
    fn whitespace() {
        assert_eq!(
            decode_inline("data:image/png;base64,Y W J j", Some(3)).unwrap(),
            b"abc"
        )
    }
    #[test]
    fn no_marker() {
        assert_eq!(decode_inline("data:text/plain,YWJj", None), Err(400))
    }
    #[test]
    fn no_comma() {
        assert_eq!(decode_inline("data:text/plain;base64", None), Err(400))
    }
    #[test]
    fn no_param_value() {
        assert_eq!(
            decode_inline("data:text/plain;x=;base64,YWJj", None),
            Err(400)
        )
    }
    #[test]
    fn bad_param() {
        assert_eq!(decode_inline("data:;broken;base64,YWJj", None), Err(400))
    }
    #[test]
    fn invalid() {
        assert_eq!(decode_inline("!!!!", None), Err(400))
    }
    #[test]
    fn missing() {
        assert_eq!(decode_inline("YQ", None), Err(400))
    }
    #[test]
    fn alphabet() {
        assert_eq!(decode_inline("-_==", None), Err(400))
    }
    #[test]
    fn many() {
        assert_eq!(decode_inline("a===", None), Err(400))
    }
    #[test]
    fn multiple_pad() {
        assert_eq!(decode_inline("YQ==YQ==", None), Err(400))
    }
    #[test]
    fn too_large() {
        assert_eq!(decode_inline("YWJj", Some(2)), Err(413))
    }
    #[test]
    fn early() {
        assert_eq!(decode_inline("Y W J j Z A = =", Some(3)), Err(413))
    }
    #[test]
    fn zero() {
        assert!(decode_inline("", Some(0)).unwrap().is_empty())
    }
    #[test]
    fn cap() {
        assert_eq!(ATTACHMENT_MAX_BYTES, 268435456)
    }
}

mod session {
    use super::*;
    #[test]
    fn single() {
        let t = Temp::new();
        let files = session(&t);
        let r = files.inline("demo.txt", "YWJj", None).unwrap();
        assert!(r.uploaded);
        assert_eq!(r.path, t.0.join("attachments/demo.txt"));
        assert_eq!(r.reference, "attachments/demo.txt");
        assert_eq!(fs::read(r.path).unwrap(), b"abc")
    }
    #[test]
    fn empty_name() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(
            files.inline("", "YQ==", None).unwrap().reference,
            "attachments/attachment"
        )
    }
    #[test]
    fn quoted() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(
            files
                .inline("some file.txt", "YQ==", None)
                .unwrap()
                .reference,
            "`attachments/some file.txt`"
        )
    }
    #[test]
    fn parent() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(
            files
                .inline("../../name.txt", "YQ==", None)
                .unwrap()
                .reference,
            "attachments/name.txt"
        )
    }
    #[test]
    fn conflict() {
        let t = Temp::new();
        let files = session(&t);
        let first = files.inline("same.txt", "YQ==", None).unwrap();
        let second = files.inline("same.txt", "Yg==", None).unwrap();
        assert_eq!(second.reference, "attachments/same-2.txt");
        assert_eq!(fs::read(first.path).unwrap(), b"a");
        assert_eq!(fs::read(second.path).unwrap(), b"b")
    }
    #[test]
    fn many() {
        let t = Temp::new();
        let files = session(&t);
        for n in 1..=4 {
            let r = files.inline("a.tar.gz", "YQ==", None).unwrap();
            if n > 1 {
                assert_eq!(r.reference, format!("attachments/a.tar-{n}.gz"))
            }
        }
    }
    #[test]
    fn no_ext() {
        let t = Temp::new();
        let files = session(&t);
        files.inline("note", "YQ==", None).unwrap();
        assert_eq!(
            files.inline("note", "YQ==", None).unwrap().reference,
            "attachments/note-2"
        )
    }
    #[test]
    fn folder() {
        let t = Temp::new();
        let files = session(&t);
        fs::create_dir_all(t.0.join("attachments/name")).unwrap();
        assert_eq!(
            files.inline("name", "YQ==", None).unwrap().reference,
            "attachments/name-2"
        )
    }
    #[test]
    fn rejected() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(files.inline("bad", "?", None).unwrap_err(), 400);
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn over() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(files.inline("x", "YWJj", Some(1)).unwrap_err(), 413);
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn parallel() {
        let t = Temp::new();
        let files = session(&t);
        let shared = std::sync::Arc::new(files);
        let threads = (0..8)
            .map(|i| {
                let s = shared.clone();
                std::thread::spawn(move || {
                    s.inline("same.txt", if i % 2 == 0 { "YQ==" } else { "Yg==" }, None)
                        .unwrap()
                        .path
                })
            })
            .collect::<Vec<_>>();
        let results = threads
            .into_iter()
            .map(|th| th.join().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(results.len(), 8);
        assert!(results.iter().all(|p| p.metadata().unwrap().len() == 1))
    }
    #[test]
    fn in_place() {
        let t = Temp::new();
        let files = session(&t);
        let p = t.0.join("in place");
        fs::write(&p, b"abc").unwrap();
        let r = files.selected(&p, None).unwrap();
        assert!(!r.uploaded);
        assert_eq!(r.reference, "`in place`");
        assert_eq!(p, r.path);
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn nested() {
        let t = Temp::new();
        let files = session(&t);
        let p = t.0.join("docs");
        fs::create_dir(&p).unwrap();
        fs::write(p.join("test"), b"abc").unwrap();
        assert_eq!(
            files.selected(&p.join("test"), None).unwrap().reference,
            "docs/test"
        )
    }
    #[test]
    fn dir() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(files.selected(&t.0, None).unwrap_err(), 400)
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(files.selected(&t.0.join("missing"), None).unwrap_err(), 404)
    }
    #[test]
    fn staged_in_place() {
        let t = Temp::new();
        let files = session(&t);
        let d = source(&t.0);
        let p = Path::new(d["path"].as_str().unwrap());
        let a = files.selected(p, None).unwrap();
        assert!(a.uploaded);
        assert_ne!(a.path, p);
        assert_eq!(fs::read(a.path).unwrap(), b"data")
    }
    #[test]
    fn ordinary_uploads() {
        let t = Temp::new();
        let files = session(&t);
        let p = t.0.join("uploads");
        fs::create_dir(&p).unwrap();
        let path = p.join("ordinary");
        fs::write(&path, b"x").unwrap();
        assert!(!files.selected(&path, None).unwrap().uploaded)
    }
    #[test]
    fn receipt() {
        let t = Temp::new();
        let files = session(&t);
        let d = source(&t.0);
        let r = files
            .browser(&d, "local", std::slice::from_ref(&t.0))
            .unwrap();
        assert!(r.uploaded);
        assert!(r.reference.starts_with("attachments/web-"));
        fs::remove_file(d["path"].as_str().unwrap()).unwrap();
        assert_eq!(fs::read(r.path).unwrap(), b"data")
    }
    #[test]
    fn again() {
        let t = Temp::new();
        let files = session(&t);
        let d = source(&t.0);
        let copy = || {
            files
                .browser(&d, "local", std::slice::from_ref(&t.0))
                .unwrap()
        };
        assert_ne!(copy().path, copy().path)
    }
    #[test]
    fn foreign() {
        let t = Temp::new();
        let files = session(&t);
        let d = source(&t.0);
        assert_eq!(
            files
                .browser(&d, "other", std::slice::from_ref(&t.0))
                .unwrap_err(),
            403
        );
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn denied() {
        let t = Temp::new();
        let files = session(&t);
        assert_eq!(files.browser(&source(&t.0), "local", &[]).unwrap_err(), 403)
    }
    #[test]
    fn untrusted() {
        let t = Temp::new();
        let files = session(&t);
        let d = json!({"profile_home":t.0,"install_id":"local","path":t.0.join("private")});
        assert!(files
            .browser(&d, "local", std::slice::from_ref(&t.0))
            .is_err())
    }
    #[test]
    fn cross_profile() {
        let t = Temp::new();
        let files = session(&t);
        let other = Temp::new();
        let d = source(&other.0);
        let r = files
            .browser(&d, "local", std::slice::from_ref(&other.0))
            .unwrap();
        assert!(r.path.starts_with(&t.0));
        assert_eq!(fs::read(r.path).unwrap(), b"data")
    }
    #[test]
    fn not_allowed() {
        let t = Temp::new();
        let files = session(&t);
        let other = Temp::new();
        let d = source(&other.0);
        assert_eq!(
            files
                .browser(&d, "local", std::slice::from_ref(&t.0))
                .unwrap_err(),
            403
        )
    }
    #[test]
    fn outside() {
        let t = Temp::new();
        let files = session(&t);
        let other = Temp::new();
        let p = other.0.join("readme");
        fs::write(&p, b"data").unwrap();
        let a = files.selected(&p, Some(4)).unwrap();
        assert!(a.uploaded);
        assert_eq!(a.reference, "attachments/readme");
        assert!(p.exists())
    }
    #[test]
    fn outside_size() {
        let t = Temp::new();
        let files = session(&t);
        let other = Temp::new();
        let p = other.0.join("readme");
        fs::write(&p, b"data").unwrap();
        assert_eq!(files.selected(&p, Some(3)).unwrap_err(), 413);
        assert!(!t.0.join("attachments/readme").exists())
    }
}
#[test]
fn workspace_required() {
    let t = Temp::new();
    assert_eq!(
        SessionFiles::new(&t.0, &t.0.join("absent")).err(),
        Some(404)
    )
}
#[test]
fn file_workspace() {
    let t = Temp::new();
    let p = t.0.join("file");
    fs::write(&p, b"").unwrap();
    assert_eq!(SessionFiles::new(&t.0, &p).err(), Some(400))
}
#[test]
fn absolute_reference() {
    let t = Temp::new();
    let w = Temp::new();
    let f = SessionFiles::new(&t.0, &w.0).unwrap();
    let a = f.inline("sample", "YQ==", None).unwrap();
    assert_eq!(a.reference, format_ref_value(a.path.to_str().unwrap()))
}
#[cfg(unix)]
#[test]
fn dangling_link() {
    let t = Temp::new();
    let files = session(&t);
    let root = t.0.join("attachments");
    fs::create_dir(&root).unwrap();
    let target = t.0.join("outside");
    std::os::unix::fs::symlink(&target, root.join("sample")).unwrap();
    let a = files.inline("sample", "YQ==", None).unwrap();
    assert_eq!(a.reference, "attachments/sample-2");
    assert!(!target.exists())
}
#[cfg(unix)]
#[test]
fn linked_workspace_file() {
    let t = Temp::new();
    let other = Temp::new();
    let p = other.0.join("outside");
    fs::write(&p, b"sample").unwrap();
    let link = t.0.join("alias");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    let a = session(&t).selected(&link, None).unwrap();
    assert!(a.uploaded);
    assert_eq!(a.reference, "attachments/outside")
}
