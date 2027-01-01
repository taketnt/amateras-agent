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
use amateras_agent::{
    gateway::session_ingress_media::{admit_attachments, restore_attachments},
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::uploads::Uploads,
        web_server_app::{App, Request},
    },
};
fn upload(home: &Path, name: &str, mime: &str, data: &str, clip: bool) -> Value {
    let host = Uploads {
        profiles: [("work".into(), home.to_owned())].into(),
        default_profile: "work",
        install_id: Some("install"),
        writable: true,
        images: &(),
        streams: &(),
    };
    let app = App::new("https://app.example", "", 65536, "webapp").unwrap();
    let p = Principal {
        user: "owner".into(),
        provider: "local".into(),
        source: Source::Session,
        local_owner: true,
        profile: Some("work".into()),
    };

    let raw = json!({"filename":name,"data_url":format!("data:{mime};base64,{data}")}).to_string();
    app.dispatch(
        Request {
            method: "POST",
            target: if clip {
                "/api/chat/media-upload"
            } else {
                "/api/chat/image-upload"
            },
            host: "app.example",
            origin: Some("https://app.example"),
            length: None,
            content_type: Some("application/json"),
            principal: Some(&p),
        },
        raw.as_bytes(),
        &host,
    )
    .unwrap()
}
fn capture(t: &Temp, a: &AuthorityConnection, m: &SessionMedia, items: &[Value]) -> Value {
    let p = m
        .prepare(a, &json!({"session_id":"s","attachments":items}))
        .unwrap();
    admit_attachments(
        &t.0.join("archive"),
        &t.0.join("cache"),
        &p["attachments"],
        128,
        None,
    )
    .unwrap()
}
fn roundtrip(name: &str, mime: &str, data: &str, clip: bool, expected: &str, explicit: bool) {
    let t = Temp::new();
    let mut a = actor();
    let mut m = cache(&t);
    let web = upload(&t.0, name, mime, data, clip);
    let path = Path::new(web["path"].as_str().unwrap());
    let bytes = fs::read(path).unwrap();
    let r = m.select(&a, "s", path, clip).unwrap();
    assert_eq!(r["mime"], expected);
    let mut p = json!({"session_id":"s","submission_id":"turn","text":"send"});
    if explicit {
        p["attachments"] = json!([r])
    } else {
        let reply = m
            .attach(
                &mut a,
                if clip { "media.attach" } else { "image.attach" },
                &json!({"session_id":"s","path":path}),
                false,
            )
            .unwrap();
        assert_eq!(reply["path"], r["path"]);
    }
    fs::remove_file(path).unwrap();
    let record = a
        .submit_with_media(&p, explicit, |conn, q| {
            let prepared = m.prepare(conn, q)?;
            admit_attachments(
                &t.0.join("archive"),
                &t.0.join("cache"),
                &prepared["attachments"],
                128,
                None,
            )
        })
        .unwrap();
    assert!(a.staged("s").is_empty());
    fs::remove_file(r["path"].as_str().unwrap()).unwrap();
    let restored = restore_attachments(&t.0.join("archive"), &record).unwrap();
    assert_eq!(restored["media_types"], json!([expected]));
    assert_eq!(
        restored["message_type"] == "audio",
        expected.starts_with("audio/")
    );
    assert_eq!(
        fs::read(restored["media_urls"][0].as_str().unwrap()).unwrap(),
        bytes
    );
}

mod explicit {
    use super::*;
    #[test]
    fn png() {
        roundtrip(
            "a.png",
            "image/png",
            "iVBORw0KGgo=",
            false,
            "image/png",
            true,
        );
    }
    #[test]
    fn jpg() {
        roundtrip("a.jpg", "image/jpeg", "/9j/", false, "image/jpeg", true);
    }
    #[test]
    fn gif() {
        roundtrip("a.gif", "image/gif", "R0lGODlh", false, "image/gif", true);
    }
    #[test]
    fn webp() {
        roundtrip(
            "a.webp",
            "image/webp",
            "UklGRgAAAABXRUJQ",
            false,
            "image/webp",
            true,
        );
    }
    #[test]
    fn mp3() {
        roundtrip("a.mp3", "audio/mpeg", "QQ==", true, "audio/mpeg", true);
    }
    #[test]
    fn wav() {
        roundtrip("a.wav", "audio/wav", "QQ==", true, "audio/wav", true);
    }
    #[test]
    fn m4a() {
        roundtrip("a.m4a", "audio/mp4", "QQ==", true, "audio/mp4", true);
    }
    #[test]
    fn aac() {
        roundtrip("a.aac", "audio/aac", "QQ==", true, "audio/aac", true);
    }
    #[test]
    fn ogg() {
        roundtrip("a.ogg", "audio/ogg", "QQ==", true, "audio/ogg", true);
    }
    #[test]
    fn oga() {
        roundtrip("a.oga", "audio/ogg", "QQ==", true, "audio/ogg", true);
    }
    #[test]
    fn opus() {
        roundtrip("a.opus", "audio/opus", "QQ==", true, "audio/opus", true);
    }
    #[test]
    fn flac() {
        roundtrip("a.flac", "audio/flac", "QQ==", true, "audio/flac", true);
    }
    #[test]
    fn weba() {
        roundtrip("a.weba", "audio/webm", "QQ==", true, "audio/webm", true);
    }
    #[test]
    fn mp4() {
        roundtrip("a.mp4", "video/mp4", "Vg==", true, "video/mp4", true);
    }
    #[test]
    fn m4v() {
        roundtrip("a.m4v", "video/mp4", "Vg==", true, "video/mp4", true);
    }
    #[test]
    fn mov() {
        roundtrip(
            "a.mov",
            "video/quicktime",
            "Vg==",
            true,
            "video/quicktime",
            true,
        );
    }
    #[test]
    fn mkv() {
        roundtrip(
            "a.mkv",
            "video/x-matroska",
            "Vg==",
            true,
            "video/x-matroska",
            true,
        );
    }
    #[test]
    fn webm() {
        roundtrip("a.webm", "video/webm", "Vg==", true, "video/webm", true);
    }
    #[test]
    fn mp4_stream() {
        roundtrip("a.mp4", "audio/mp4", "QQ==", true, "audio/mp4", true);
    }
    #[test]
    fn ogg_stream() {
        roundtrip("a.ogg", "video/ogg", "Vg==", true, "video/ogg", true);
    }
    #[test]
    fn webm_stream() {
        roundtrip("a.webm", "audio/webm", "QQ==", true, "audio/webm", true);
    }
    #[test]
    fn mkv_stream() {
        roundtrip("a.mkv", "audio/mkv", "QQ==", true, "audio/mkv", true);
    }
}

mod staged {
    use super::*;
    #[test]
    fn png() {
        roundtrip(
            "a.png",
            "image/png",
            "iVBORw0KGgo=",
            false,
            "image/png",
            false,
        );
    }
    #[test]
    fn jpg() {
        roundtrip("a.jpg", "image/jpeg", "/9j/", false, "image/jpeg", false);
    }
    #[test]
    fn gif() {
        roundtrip("a.gif", "image/gif", "R0lGODlh", false, "image/gif", false);
    }
    #[test]
    fn webp() {
        roundtrip(
            "a.webp",
            "image/webp",
            "UklGRgAAAABXRUJQ",
            false,
            "image/webp",
            false,
        );
    }
    #[test]
    fn mp3() {
        roundtrip("a.mp3", "audio/mpeg", "QQ==", true, "audio/mpeg", false);
    }
    #[test]
    fn wav() {
        roundtrip("a.wav", "audio/wav", "QQ==", true, "audio/wav", false);
    }
    #[test]
    fn m4a() {
        roundtrip("a.m4a", "audio/mp4", "QQ==", true, "audio/mp4", false);
    }
    #[test]
    fn aac() {
        roundtrip("a.aac", "audio/aac", "QQ==", true, "audio/aac", false);
    }
    #[test]
    fn ogg() {
        roundtrip("a.ogg", "audio/ogg", "QQ==", true, "audio/ogg", false);
    }
    #[test]
    fn oga() {
        roundtrip("a.oga", "audio/ogg", "QQ==", true, "audio/ogg", false);
    }
    #[test]
    fn opus() {
        roundtrip("a.opus", "audio/opus", "QQ==", true, "audio/opus", false);
    }
    #[test]
    fn flac() {
        roundtrip("a.flac", "audio/flac", "QQ==", true, "audio/flac", false);
    }
    #[test]
    fn weba() {
        roundtrip("a.weba", "audio/webm", "QQ==", true, "audio/webm", false);
    }
    #[test]
    fn mp4() {
        roundtrip("a.mp4", "video/mp4", "Vg==", true, "video/mp4", false);
    }
    #[test]
    fn m4v() {
        roundtrip("a.m4v", "video/mp4", "Vg==", true, "video/mp4", false);
    }
    #[test]
    fn mov() {
        roundtrip(
            "a.mov",
            "video/quicktime",
            "Vg==",
            true,
            "video/quicktime",
            false,
        );
    }
    #[test]
    fn mkv() {
        roundtrip(
            "a.mkv",
            "video/x-matroska",
            "Vg==",
            true,
            "video/x-matroska",
            false,
        );
    }
    #[test]
    fn webm() {
        roundtrip("a.webm", "video/webm", "Vg==", true, "video/webm", false);
    }
    #[test]
    fn mp4_stream() {
        roundtrip("a.mp4", "audio/mp4", "QQ==", true, "audio/mp4", false);
    }
    #[test]
    fn ogg_stream() {
        roundtrip("a.ogg", "video/ogg", "Vg==", true, "video/ogg", false);
    }
    #[test]
    fn webm_stream() {
        roundtrip("a.webm", "audio/webm", "QQ==", true, "audio/webm", false);
    }
    #[test]
    fn mkv_stream() {
        roundtrip("a.mkv", "audio/mkv", "QQ==", true, "audio/mkv", false);
    }
}

mod invalid_archive {
    use super::*;
    #[test]
    fn empty_digest() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] = json!("");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn short() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] = json!("ff");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn invalid() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] =
            json!("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn wrong() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] =
            json!("0000000000000000000000000000000000000000000000000000000000000000");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn null_digest() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] = json!(null);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn number() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["sha256"] = json!(3);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn null_size() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!(null);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn short_size() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!(5);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn negative() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!(-1);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn large() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!(7);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn text() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!("6");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn float_size() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["size"] = json!(6.5);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn extra() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["other"] = json!(1);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn path() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["path"] = json!(path);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn blank() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"][0]["path"] = json!("");
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn types() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media_types"] = json!([]);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media"] = json!(null);
        assert!(restore_attachments(&root, &bad).is_err());
    }
    #[test]
    fn count() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut bad = v;
        bad["attachments_v1"]["media_types"] = json!(["image/png", "image/gif"]);
        assert!(restore_attachments(&root, &bad).is_err());
    }
}

mod archive {
    use super::*;
    #[test]
    fn other_root() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        assert!(restore_attachments(&root, &v).is_ok());
        assert!(restore_attachments(&t.0, &v).is_err());
    }
    #[test]
    fn removed() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::remove_file(v["attachments_v1"]["media"][0]["path"].as_str().unwrap()).unwrap();
        assert!(restore_attachments(&root, &v).is_err());
    }
    #[test]
    fn modified() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::write(
            v["attachments_v1"]["media"][0]["path"].as_str().unwrap(),
            b"GIF87a",
        )
        .unwrap();
        assert!(restore_attachments(&root, &v).is_err());
    }
    #[test]
    fn retry() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        assert_eq!(
            admit_attachments(
                &root,
                &t.0.join("cache"),
                &json!([r]),
                128,
                Some((&v, false))
            )
            .unwrap(),
            v
        );
    }
    #[test]
    fn removed_staging() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::remove_file(r["path"].as_str().unwrap()).unwrap();
        assert_eq!(
            admit_attachments(
                &root,
                &t.0.join("cache"),
                &json!([r]),
                128,
                Some((&v, false))
            )
            .unwrap(),
            v
        );
    }
    #[test]
    fn terminal() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::remove_file(v["attachments_v1"]["media"][0]["path"].as_str().unwrap()).unwrap();
        assert_eq!(
            admit_attachments(
                &root,
                &t.0.join("cache"),
                &json!([r]),
                128,
                Some((&v, true))
            )
            .unwrap(),
            v
        );
    }
    #[test]
    fn nonterminal() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::remove_file(v["attachments_v1"]["media"][0]["path"].as_str().unwrap()).unwrap();
        assert!(admit_attachments(
            &root,
            &t.0.join("cache"),
            &json!([r]),
            128,
            Some((&v, false))
        )
        .is_err());
    }
    #[test]
    fn changed() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        fs::write(r["path"].as_str().unwrap(), b"GIF87a").unwrap();
        assert!(admit_attachments(
            &root,
            &t.0.join("cache"),
            &json!([r]),
            128,
            Some((&v, false))
        )
        .is_err());
    }
    #[test]
    fn repeat() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        assert!(admit_attachments(
            &root,
            &t.0.join("cache"),
            &json!([r, r]),
            128,
            Some((&v, false))
        )
        .is_err());
    }
    #[test]
    fn wrong_type() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        let root = t.0.join("archive");
        let v = capture(&t, &a, &m, std::slice::from_ref(&r));
        let mut entry = r;
        entry["mime"] = json!("image/png");
        assert!(admit_attachments(
            &root,
            &t.0.join("cache"),
            &json!([entry]),
            128,
            Some((&v, false))
        )
        .is_err());
    }
}

mod batch {
    use super::*;
    #[test]
    fn zero() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            0,
            None
        )
        .is_ok());
    }
    #[test]
    fn under() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            5,
            None
        )
        .is_err());
    }
    #[test]
    fn one() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            6,
            None
        )
        .is_err());
    }
    #[test]
    fn almost() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            11,
            None
        )
        .is_err());
    }
    #[test]
    fn exact() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            12,
            None
        )
        .is_ok());
    }
    #[test]
    fn over() {
        let t = Temp::new();
        let a = actor();
        let mut m = cache(&t);
        let path = t.0.join("p.gif");
        fs::write(&path, b"GIF89a").unwrap();
        let r = m.select(&a, "s", &path, false).unwrap();
        assert!(admit_attachments(
            &t.0.join("archive"),
            &t.0.join("cache"),
            &json!([r, r]),
            13,
            None
        )
        .is_ok());
    }
}
