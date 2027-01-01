#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::gateway::{
    session_controls::AuthorityConnection, session_images::SessionMedia,
};
use serde_json::{json, Value};
use std::{fs, path::Path};
use temp::Temp;
fn actor() -> AuthorityConnection {
    let mut a =
        AuthorityConnection::new("work", "here", &json!({"user_id":"owner"}), false).unwrap();
    for sid in ["s", "other"] {
        a.attach(sid, 0, |_, _, _| true).unwrap();
    }
    a
}
fn probe(data: &[u8], _: &str) -> Option<&'static str> {
    match data.first()? {
        b'A' => Some("audio"),
        b'V' => Some("video"),
        b'X' => Some("image"),
        _ => None,
    }
}
fn cache(t: &Temp) -> SessionMedia {
    SessionMedia::new(&t.0.join("cache"), probe).unwrap()
}

fn write(t: &Temp, name: &str, data: &[u8]) -> std::path::PathBuf {
    let p = t.0.join(name);
    fs::write(&p, data).unwrap();
    p
}
fn pick(path: &Path) -> Value {
    json!({"session_id":"s","path":path})
}
fn params(item: &Value) -> Value {
    json!({"session_id":"s","attachments":[item]})
}

mod captions {
    use super::*;
    #[test]
    fn bare_plain() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.into();
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn bare_spaces() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.into();
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  hello world  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "hello world");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn bare_unicode() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.into();
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}　画像 📎  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "画像 📎");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn bare_multiline() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.into();
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\na\nb  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "a\nb");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn bare_tab() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.into();
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\tnext  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "next");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn quote_plain() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("\"{p}\"");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn quote_spaces() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("\"{p}\"");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  hello world  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "hello world");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn quote_unicode() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("\"{p}\"");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}　画像 📎  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "画像 📎");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn quote_multiline() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("\"{p}\"");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\na\nb  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "a\nb");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn quote_tab() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("\"{p}\"");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\tnext  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "next");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn single_plain() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("'{p}'");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn single_spaces() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("'{p}'");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  hello world  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "hello world");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn single_unicode() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("'{p}'");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}　画像 📎  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "画像 📎");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn single_multiline() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("'{p}'");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\na\nb  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "a\nb");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn single_tab() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = format!("'{p}'");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\tnext  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "next");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn escaped_plain() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.replace(' ', "\\ ");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn escaped_spaces() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.replace(' ', "\\ ");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}  hello world  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "hello world");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn escaped_unicode() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.replace(' ', "\\ ");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}　画像 📎  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "画像 📎");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn escaped_multiline() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.replace(' ', "\\ ");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\na\nb  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "a\nb");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
    #[test]
    fn escaped_tab() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = path.to_str().unwrap();
        let base: String = p.replace(' ', "\\ ");
        let v = m
            .attach(
                &mut a,
                "image.attach",
                &json!({"session_id":"s","path":format!(" {base}\tnext  ")}),
                false,
            )
            .unwrap();
        assert_eq!(v["remainder"], "next");
        assert_eq!(v["path"], r["path"]);
        assert_eq!(a.staged("s"), [r]);
    }
}

mod selected {
    use super::*;
    #[test]
    fn snapshot() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::write(&path, b"GIF87a").unwrap();
        assert_eq!(fs::read(r["path"].as_str().unwrap()).unwrap(), b"GIF89a");
    }
    #[test]
    fn removed() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(m.prepare(&a, &params(&r)).unwrap(), params(&r));
    }
    #[test]
    fn original() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let v = json!({"path":path,"mime":"image/gif"});
        assert_eq!(m.prepare(&a, &params(&v)).unwrap(), params(&r));
    }
    #[test]
    fn forget() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(m.forget(&path));
        assert!(!m.forget(&path));
        assert!(m
            .prepare(&a, &params(&json!({"path":path,"mime":"image/gif"})))
            .is_err());
        assert!(m.prepare(&a, &params(&r)).is_ok());
    }
    #[test]
    fn changed() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::write(&path, b"GIF87a").unwrap();
        let next = m.select(&a, "s", &path, false).unwrap();
        assert_ne!(next, r);
        assert!(m.prepare(&a, &params(&r)).is_ok());
    }
    #[test]
    fn idempotent() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        assert_eq!(m.select(&a, "s", &path, false).unwrap(), r);
    }
    #[test]
    fn cross_session() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        assert_ne!(m.select(&a, "other", &path, false).unwrap(), r);
    }
    #[test]
    fn duplicate() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = json!({"session_id":"s","attachments":[r,r]});
        assert_eq!(m.prepare(&a, &p).unwrap(), p);
    }
    #[test]
    fn boundary() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = json!({"session_id":"s","attachments":vec![r;10]});
        assert_eq!(m.prepare(&a, &p).unwrap(), p);
    }
    #[test]
    fn overflow() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let p = json!({"session_id":"s","attachments":vec![r;11]});
        assert!(m.prepare(&a, &p).is_err());
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::remove_file(r["path"].as_str().unwrap()).unwrap();
        assert!(m.prepare(&a, &params(&r)).is_err());
    }
    #[test]
    fn changed_same_length() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::write(r["path"].as_str().unwrap(), b"GIF87a").unwrap();
        assert!(m.prepare(&a, &params(&r)).is_err());
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::write(r["path"].as_str().unwrap(), []).unwrap();
        assert!(m.prepare(&a, &params(&r)).is_err());
    }
    #[test]
    fn hard_link() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        fs::hard_link(r["path"].as_str().unwrap(), t.0.join("copy")).unwrap();
        assert!(m.prepare(&a, &params(&r)).is_err());
    }
    #[test]
    fn session_mismatch() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let mut p = params(&r);
        p["session_id"] = json!("other");
        assert!(m.prepare(&a, &p).is_err());
    }
    #[test]
    fn source_mismatch() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let mut p = params(&r);
        p["attachments"][0]["path"] = json!(path);
        p["attachments"][0]["mime"] = json!("image/png");
        assert!(m.prepare(&a, &p).is_err());
    }
    #[test]
    fn external_copy() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        let r = m.select(&a, "s", &path, false).unwrap();
        let f = Path::new(r["path"].as_str().unwrap());
        let out = t.0.join(f.file_name().unwrap());
        fs::copy(f, &out).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":out,"mime":"image/gif"})))
            .is_err());
    }
}

mod invalid_entries {
    use super::*;
    #[test]
    fn absent() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!({}))).is_err());
    }
    #[test]
    fn path_only() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!({"path":"x"}))).is_err());
    }
    #[test]
    fn mime_only() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"mime":"image/gif"})))
            .is_err());
    }
    #[test]
    fn number() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!(5))).is_err());
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!(null))).is_err());
    }
    #[test]
    fn list() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!([]))).is_err());
    }
    #[test]
    fn multiple() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m.prepare(&a, &params(&json!([1, 2]))).is_err());
    }
    #[test]
    fn path_number() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":4,"mime":"image/gif"})))
            .is_err());
    }
    #[test]
    fn blank_path() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":" ","mime":"image/png"})))
            .is_err());
    }
    #[test]
    fn empty_mime() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":"x","mime":""})))
            .is_err());
    }
    #[test]
    fn bool_mime() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":"x","mime":true})))
            .is_err());
    }
    #[test]
    fn remote() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(
                &a,
                &params(&json!({"path":"https://example.org/x.jpg","mime":"image/jpeg"}))
            )
            .is_err());
    }
    #[test]
    fn local() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(
                &a,
                &params(&json!({"path":"file:///x.jpg","mime":"image/jpeg"}))
            )
            .is_err());
    }
    #[test]
    fn relative() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(&a, &params(&json!({"path":"../x","mime":"audio/wav"})))
            .is_err());
    }
    #[test]
    fn extra() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(
                &a,
                &params(&json!({"path":"x","mime":"image/png","size":1}))
            )
            .is_err());
    }
    #[test]
    fn hash() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .prepare(
                &a,
                &params(&json!({"path":"upload_123.png","mime":"image/png"}))
            )
            .is_err());
    }
}

mod invalid_sources {
    use super::*;
    #[test]
    fn empty() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.gif", b"");
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn wrong_image() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.png", b"PDF");
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn fake_bmp() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.bmp", b"BM");
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn image_as_clip() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.wav", b"GIF89a");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn audio_as_image() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.png", b"A");
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn unsupported() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.exe", b"V");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn missing_ext() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x", b"V");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn multiple() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.mp3.jpg", b"A");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn unrecognized() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.mp3", b"X");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn not_probed() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.mp3", b"?");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn mismatch() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.mp3", b"V");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
    #[test]
    fn audio_mov() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "x.mov", b"A");
        assert!(m.select(&a, "s", &p, true).is_err());
    }
}

mod picker {
    use super::*;
    #[test]
    fn not_found() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        assert!(m.select(&a, "s", &t.0.join("no"), false).is_err());
    }
    #[test]
    fn directory() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        assert!(m.select(&a, "s", &t.0, false).is_err());
    }
    #[test]
    fn relative() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        assert!(m.select(&a, "s", Path::new("img.gif"), false).is_err());
    }
    #[test]
    fn unknown_session() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "p", b"GIF89a");
        assert!(m.select(&a, "unknown", &p, false).is_err());
    }
    #[test]
    fn hardlink() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "p", b"GIF89a");
        fs::hard_link(&p, t.0.join("q")).unwrap();
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn capacity() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        for i in 0..64 {
            let p = write(&t, &i.to_string(), b"GIF89a");
            m.select(&a, "s", &p, false).unwrap();
        }
        let last = write(&t, "64", b"GIF89a");
        assert!(m.select(&a, "s", &last, false).is_err());
        m.select(&a, "s", &t.0.join("2"), false).unwrap();
        assert!(m.forget(&t.0.join("2")));
        assert!(m.select(&a, "s", &last, false).is_ok());
    }
    #[test]
    fn large_image() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "image", b"GIF89a");
        fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_len((25 << 20) + 1)
            .unwrap();
        assert!(m.select(&a, "s", &p, false).is_err());
    }
    #[test]
    fn large_clip() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let p = write(&t, "a.wav", b"A");
        fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_len((64 << 20) + 1)
            .unwrap();
        assert!(m.select(&a, "s", &p, true).is_err());
    }
}

mod path_actions {
    use super::*;
    #[test]
    fn longest() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        let b = write(&t, "a b.gif new", b"GIF87a");
        let second = m.select(&a, "s", &b, false).unwrap();
        let v = m.attach(&mut a, "image.attach", &pick(&b), false).unwrap();
        assert_eq!(v["path"], second["path"]);
    }
    #[test]
    fn wrong_kind() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .attach(&mut a, "media.attach", &pick(&path), false)
            .is_err());
    }
    #[test]
    fn unregistered() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        let b = write(&t, "b.gif", b"GIF89a");
        assert!(m.attach(&mut a, "image.attach", &pick(&b), false).is_err());
    }
    #[test]
    fn prefix() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .attach(
                &mut a,
                "image.attach",
                &pick(&path.with_extension("gifx")),
                false
            )
            .is_err());
    }
    #[test]
    fn unknown_method() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        assert!(m
            .attach(&mut a, "file.attach", &pick(&path), false)
            .is_err());
    }
    #[test]
    fn explicit() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        let v = m
            .attach(&mut a, "image.attach", &pick(&path), true)
            .unwrap();
        assert!(v.get("mime").is_none());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn detached() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        a.detach("s");
        assert!(m
            .attach(&mut a, "image.attach", &pick(&path), false)
            .is_err());
    }
    #[test]
    fn draining() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        a.draining = true;
        assert!(m
            .attach(&mut a, "image.attach", &pick(&path), false)
            .is_err());
    }
    #[test]
    fn revoked() {
        let t = Temp::new();
        let mut a = actor();
        let mut m = cache(&t);
        let path = write(&t, "a b.gif", b"GIF89a");
        m.select(&a, "s", &path, false).unwrap();
        m.forget(&path);
        assert!(m
            .attach(&mut a, "image.attach", &pick(&path), false)
            .is_err());
    }
}
#[cfg(unix)]
#[test]
fn symlink_source() {
    let t = Temp::new();
    let a = actor();
    let mut m = cache(&t);
    let p = write(&t, "image", b"GIF89a");
    let link = t.0.join("link");
    std::os::unix::fs::symlink(p, &link).unwrap();
    assert!(m.select(&a, "s", &link, false).is_err());
}
