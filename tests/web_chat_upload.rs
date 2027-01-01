#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::uploads::{StreamKind, Streams, Uploads},
        web_server_app::{App, Request},
        web_upload_limit::*,
    },
    tui_gateway::prompt_attachments::SessionFiles,
};
use serde_json::{json, Value};
use std::{cell::Cell, fs, path::Path};
use temp::Temp;
const MIME: &str = "multipart/form-data; boundary=xyz";
const JSON: &str = "application/json";
const ORIGIN: &str = "https://app.example";
const GIF: &str = "data:image/gif;base64,R0lGODlh";
struct Browser {
    t: Temp,
    profile: Option<String>,
    authenticated: bool,
    writable: bool,
    surface: &'static str,
    install: Option<&'static str>,
    probe: Cell<usize>,
    detected: Option<StreamKind>,
}
impl Streams for Browser {
    fn probe(&self, p: &Path) -> Option<StreamKind> {
        assert!(p.is_file());
        self.probe.set(self.probe.get() + 1);
        self.detected
    }
}
type Response = Result<Value, u16>;
impl Browser {
    fn new() -> Self {
        let t = Temp::new();
        let named = t.0.join("profiles/work");
        fs::create_dir_all(&named).unwrap();
        fs::write(named.join("config.yaml"), b"{}").unwrap();
        Self {
            t,
            profile: None,
            authenticated: true,
            writable: true,
            surface: "webapp",
            install: Some("device"),
            probe: Cell::new(0),
            detected: None,
        }
    }
    fn app(&self) -> App {
        App::new(ORIGIN, "", CHAT_MEDIA_BODY_MAX_BYTES * 2, self.surface).unwrap()
    }
    fn raw(&self, op: &str, mime: &str, data: &[u8], length: Option<&str>) -> Response {
        let p = Principal {
            user: "user".into(),
            source: Source::Session,
            provider: "local".into(),
            profile: self.profile.clone(),
            local_owner: true,
        };
        let host = Uploads {
            profiles: [
                ("main".into(), self.t.0.clone()),
                ("work".into(), self.t.0.join("profiles/work")),
            ]
            .into(),
            default_profile: "main",
            install_id: self.install,
            writable: self.writable,
            images: &(),
            streams: self,
        };
        self.app().dispatch(
            Request {
                method: "POST",
                target: &format!("/api/chat/{op}"),
                host: "app.example",
                origin: Some(ORIGIN),
                length,
                content_type: Some(mime),
                principal: self.authenticated.then_some(&p),
            },
            data,
            &host,
        )
    }
    fn json(&self, op: &str, v: Value) -> Response {
        self.raw(op, JSON, v.to_string().as_bytes(), None)
    }
    fn part(&self, op: &str, name: &str, mime: &str, data: &[u8]) -> Response {
        let mut b=format!("--xyz\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
        b.extend_from_slice(data);
        b.extend_from_slice(b"\r\n--xyz--\r\n");
        self.raw(op, MIME, &b, None)
    }
    fn file(&self, op: &str) -> Response {
        self.part(op, "notes.txt", "text/plain", b"abc")
    }
    fn image(&self, op: &str) -> Response {
        self.json(op, json!({"data_url":GIF,"filename":"pic.gif"}))
    }
}
fn path(v: &Value) -> &Path {
    Path::new(v["path"].as_str().unwrap())
}

mod security {
    use super::*;
    #[test]
    fn file() {
        let mut h = Browser::new();
        h.writable = false;
        assert_eq!(h.file("file-upload"), Err(403))
    }
    #[test]
    fn media() {
        let mut h = Browser::new();
        h.writable = false;
        assert_eq!(h.file("media-upload"), Err(403))
    }
    #[test]
    fn image() {
        let mut h = Browser::new();
        h.writable = false;
        assert_eq!(h.file("image-upload"), Err(403))
    }
    #[test]
    fn gateway_file() {
        let mut h = Browser::new();
        h.surface = "gateway";
        assert_eq!(h.file("file-upload"), Err(404))
    }
    #[test]
    fn gateway_media() {
        let mut h = Browser::new();
        h.surface = "gateway";
        assert_eq!(h.file("media-upload"), Err(404))
    }
    #[test]
    fn gateway_image() {
        let mut h = Browser::new();
        h.surface = "gateway";
        assert_eq!(h.file("image-upload"), Err(404))
    }
    #[test]
    fn logged_out() {
        let mut h = Browser::new();
        h.authenticated = false;
        assert_eq!(h.file("file-upload"), Err(401))
    }
    #[test]
    fn logged_out_media() {
        let mut h = Browser::new();
        h.authenticated = false;
        assert_eq!(h.file("media-upload"), Err(401))
    }
    #[test]
    fn logged_out_image() {
        let mut h = Browser::new();
        h.authenticated = false;
        assert_eq!(h.file("image-upload"), Err(401))
    }
    #[test]
    fn scoped() {
        let mut h = Browser::new();
        h.profile = Some("work".into());
        let r = h.file("file-upload").unwrap();
        assert!(path(&r).starts_with(h.t.0.join("profiles/work/uploads")))
    }
    #[test]
    fn scoped_image() {
        let mut h = Browser::new();
        h.profile = Some("work".into());
        let r = h.image("image-upload").unwrap();
        assert!(path(&r).starts_with(h.t.0.join("profiles/work/images")))
    }
    #[test]
    fn cross() {
        let mut h = Browser::new();
        h.profile = Some("main".into());
        assert_eq!(h.file("file-upload?profile=work"), Err(403))
    }
    #[test]
    fn body_scope() {
        let mut h = Browser::new();
        h.profile = Some("main".into());
        assert_eq!(
            h.json("image-upload", json!({"data_url":GIF,"profile":"work"})),
            Err(403)
        )
    }
    #[test]
    fn legacy() {
        let mut h = Browser::new();
        h.install = None;
        let r = h.file("file-upload").unwrap();
        assert!(r.get("staged_upload").is_none());
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn unavailable() {
        let mut h = Browser::new();
        h.install = Some("");
        let r = h.file("file-upload").unwrap();
        assert!(r.get("staged_upload").is_none())
    }
}

mod binding {
    use super::*;
    #[test]
    fn all() {
        let h = Browser::new();
        assert_eq!(h.file("file-upload?profile=all"), Err(403))
    }
    #[test]
    fn all_image() {
        let h = Browser::new();
        assert_eq!(h.file("image-upload?profile=all"), Err(403))
    }
    #[test]
    fn all_media() {
        let h = Browser::new();
        assert_eq!(h.file("media-upload?profile=all"), Err(403))
    }
    #[test]
    fn missing() {
        let h = Browser::new();
        assert_eq!(h.file("file-upload?profile=gone"), Err(404))
    }
    #[test]
    fn deleted() {
        let h = Browser::new();
        fs::remove_dir_all(h.t.0.join("profiles/work")).unwrap();
        assert_eq!(h.file("file-upload?profile=work"), Err(404));
        assert!(!h.t.0.join("profiles/work").exists())
    }
    #[test]
    fn retired() {
        let h = Browser::new();
        fs::create_dir(h.t.0.join("profiles/.deleted")).unwrap();
        fs::write(h.t.0.join("profiles/.deleted/work"), b"deleted").unwrap();
        assert_eq!(h.image("image-upload?profile=work"), Err(404))
    }
    #[test]
    fn body_only() {
        let h = Browser::new();
        assert_eq!(
            h.json("image-upload", json!({"data_url":GIF,"profile":"work"})),
            Err(400)
        )
    }
    #[test]
    fn conflict() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload?profile=work",
                json!({"data_url":GIF,"profile":"main"})
            ),
            Err(400)
        )
    }
    #[test]
    fn same() {
        let h = Browser::new();
        let v = h
            .json(
                "image-upload?profile=work",
                json!({"data_url":GIF,"profile":"work"}),
            )
            .unwrap();
        assert!(path(&v).starts_with(h.t.0.join("profiles/work/images")))
    }
    #[test]
    fn file_json() {
        let h = Browser::new();
        assert_eq!(h.json("file-upload", json!({"data_url":GIF})), Err(415))
    }
    #[test]
    fn file_empty() {
        let h = Browser::new();
        assert_eq!(h.raw("file-upload", MIME, &[], None), Err(422))
    }
    #[test]
    fn bad_file() {
        let h = Browser::new();
        assert_eq!(h.raw("file-upload", MIME, b"bad", None), Err(400))
    }
    #[test]
    fn bad_body() {
        let h = Browser::new();
        assert_eq!(h.raw("image-upload", JSON, b"{", None), Err(422))
    }
    #[test]
    fn bad_type() {
        let h = Browser::new();
        assert_eq!(h.raw("media-upload", "audio/ogg", b"test", None), Err(415))
    }
    #[test]
    fn field() {
        let h = Browser::new();
        assert_eq!(h.json("image-upload", json!({})), Err(422))
    }
    #[test]
    fn bad() {
        let h = Browser::new();
        assert_eq!(h.json("image-upload", json!({"data_url":1})), Err(422))
    }
    #[test]
    fn bad_filename() {
        let h = Browser::new();
        assert_eq!(
            h.json("image-upload", json!({"data_url":"","filename":2})),
            Err(422)
        )
    }
    #[test]
    fn null_value() {
        let h = Browser::new();
        assert_eq!(h.json("image-upload", json!({"data_url":null})), Err(422))
    }
    #[test]
    fn raw_array() {
        let h = Browser::new();
        assert_eq!(h.json("image-upload", json!([])), Err(422))
    }
    #[test]
    fn large_file() {
        let h = Browser::new();
        assert_eq!(
            h.raw(
                "file-upload",
                MIME,
                &[],
                Some(&(CHAT_FILE_BODY_MAX_BYTES + 1).to_string())
            ),
            Err(413)
        )
    }
    #[test]
    fn large_image() {
        let h = Browser::new();
        assert_eq!(
            h.raw(
                "image-upload",
                MIME,
                &[],
                Some(&(CHAT_IMAGE_BODY_MAX_BYTES + 1).to_string())
            ),
            Err(413)
        )
    }
    #[test]
    fn large_media() {
        let h = Browser::new();
        assert_eq!(
            h.raw(
                "media-upload",
                MIME,
                &[],
                Some(&(CHAT_MEDIA_BODY_MAX_BYTES + 1).to_string())
            ),
            Err(413)
        )
    }
}

mod browser_files {
    use super::*;
    #[test]
    fn reply() {
        let h = Browser::new();
        let r = h.file("file-upload").unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(r["size"], 3);
        assert_eq!(r["staged_upload"]["path"], r["path"]);
        assert_eq!(r["staged_upload"]["install_id"], "device");
        assert_eq!(r["staged_upload"]["profile_home"], json!(h.t.0));
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn private() {
        let h = Browser::new();
        let r = h.file("file-upload").unwrap();
        assert!(path(&r).starts_with(h.t.0.join("uploads")));
        assert!(path(&r)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("web-"))
    }
    #[test]
    fn empty() {
        let h = Browser::new();
        let r = h.part("file-upload", "", "", b"").unwrap();
        assert_eq!(r["size"], 0);
        assert!(r["path"].as_str().unwrap().ends_with("-attachment"))
    }
    #[test]
    fn binary() {
        let h = Browser::new();
        let r = h
            .part(
                "file-upload",
                "two words.pdf",
                "application/pdf",
                &[0, 255, 1, 3],
            )
            .unwrap();
        assert!(r["path"].as_str().unwrap().ends_with("-two-words.pdf"));
        assert_eq!(fs::read(path(&r)).unwrap(), [0, 255, 1, 3])
    }
    #[test]
    fn traversal() {
        let h = Browser::new();
        let r = h
            .part("file-upload", "../../a.txt", "text/plain", b"x")
            .unwrap();
        assert!(path(&r).starts_with(h.t.0.join("uploads")));
        assert!(!h.t.0.join("a.txt").exists())
    }
    #[test]
    fn unique() {
        let h = Browser::new();
        let a = h.file("file-upload").unwrap();
        let b = h.file("file-upload").unwrap();
        assert_ne!(path(&a), path(&b))
    }
    #[test]
    fn redeem() {
        let h = Browser::new();
        let r = h.file("file-upload").unwrap();
        let session = SessionFiles::new(&h.t.0, &h.t.0).unwrap();
        let a = session
            .browser(&r["staged_upload"], "device", std::slice::from_ref(&h.t.0))
            .unwrap();
        fs::remove_file(path(&r)).unwrap();
        assert!(a.uploaded);
        assert!(a.path.starts_with(h.t.0.join("attachments")));
        assert_eq!(fs::read(a.path).unwrap(), b"abc")
    }
    #[test]
    fn changed_device() {
        let h = Browser::new();
        let r = h.file("file-upload").unwrap();
        let session = SessionFiles::new(&h.t.0, &h.t.0).unwrap();
        assert_eq!(
            session
                .browser(&r["staged_upload"], "new", std::slice::from_ref(&h.t.0))
                .unwrap_err(),
            403
        )
    }
    #[test]
    fn cross_profile() {
        let h = Browser::new();
        let r = h.file("file-upload?profile=work").unwrap();
        let session = SessionFiles::new(&h.t.0, &h.t.0).unwrap();
        assert_eq!(
            session
                .browser(&r["staged_upload"], "device", std::slice::from_ref(&h.t.0))
                .unwrap_err(),
            403
        );
        let a = session
            .browser(
                &r["staged_upload"],
                "device",
                &[h.t.0.join("profiles/work")],
            )
            .unwrap();
        assert!(a.path.starts_with(h.t.0.join("attachments")))
    }
    #[test]
    fn over() {
        let h = Browser::new();
        assert_eq!(
            h.part(
                "file-upload",
                "large",
                "application/octet-stream",
                &vec![1; WEBAPP_ATTACHMENT_MAX_BYTES + 1]
            ),
            Err(413)
        );
        assert!(!h.t.0.join("uploads").exists())
    }
    #[test]
    fn limit() {
        let h = Browser::new();
        let r = h
            .part(
                "file-upload",
                "large",
                "application/octet-stream",
                &vec![1; WEBAPP_ATTACHMENT_MAX_BYTES],
            )
            .unwrap();
        assert_eq!(r["size"], WEBAPP_ATTACHMENT_MAX_BYTES)
    }
}

mod images {
    use super::*;
    #[test]
    fn json() {
        let h = Browser::new();
        let r = h.image("image-upload").unwrap();
        assert_eq!(r["bytes"], 6);
        assert_eq!(r["mime_type"], "image/gif");
        assert!(r["name"].as_str().unwrap().ends_with("_pic.gif"));
        assert_eq!(fs::read(path(&r)).unwrap(), b"GIF89a")
    }
    #[test]
    fn part() {
        let h = Browser::new();
        let r = h
            .part(
                "image-upload",
                "photo.png",
                "image/png; charset=UTF-8",
                b"GIF87a",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "image/png");
        assert_eq!(path(&r).extension().unwrap(), "gif");
        assert_eq!(path(&r).file_name().unwrap().to_str().unwrap(), r["name"])
    }
    #[test]
    fn part_same() {
        let h = Browser::new();
        let a = h
            .part("image-upload", "x.gif", "image/gif", b"GIF89a")
            .unwrap();
        let b = h.image("image-upload").unwrap();
        assert_eq!(fs::read(path(&a)).unwrap(), fs::read(path(&b)).unwrap());
        assert_ne!(path(&a), path(&b))
    }
    #[test]
    fn null_name() {
        let h = Browser::new();
        let r = h
            .json("image-upload", json!({"data_url":GIF,"filename":null}))
            .unwrap();
        assert!(r["name"].as_str().unwrap().ends_with("_pasted-image.gif"))
    }
    #[test]
    fn ignored_path() {
        let h = Browser::new();
        let r = h
            .json(
                "image-upload",
                json!({"data_url":GIF,"filename":"../../x.jpg","path":"elsewhere"}),
            )
            .unwrap();
        assert!(path(&r).starts_with(h.t.0.join("images")));
        assert!(r["name"].as_str().unwrap().ends_with("_x.gif"))
    }
    #[test]
    fn bad_multipart() {
        let h = Browser::new();
        assert_eq!(
            h.part("image-upload", "x.png", "text/plain", b"GIF89a"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn wrong_header() {
        let h = Browser::new();
        assert_eq!(
            h.part("image-upload", "x.png", "image/png", b"text"),
            Err(400)
        )
    }
    #[test]
    fn no_mime() {
        let h = Browser::new();
        assert_eq!(h.part("image-upload", "x.gif", "", b"GIF89a"), Err(400))
    }
    #[test]
    fn empty() {
        let h = Browser::new();
        assert_eq!(h.part("image-upload", "x.gif", "image/gif", b""), Err(400))
    }
    #[test]
    fn bad_url() {
        let h = Browser::new();
        assert_eq!(h.json("image-upload", json!({"data_url":"x"})), Err(400));
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn http() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload",
                json!({"data_url":"http://example.invalid/a.png"})
            ),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn bad_b64() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload",
                json!({"data_url":"data:image/png;base64,?"})
            ),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn plain() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload",
                json!({"data_url":"data:text/plain;base64,R0lGODlh"})
            ),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn unsupported() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload",
                json!({"data_url":"data:image/svg+xml;base64,PHN2Zz4="})
            ),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
    #[test]
    fn bmp() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "image-upload",
                json!({"data_url":"data:image/bmp;base64,Qk0="})
            ),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists())
    }
}

mod clips {
    use super::*;
    #[test]
    fn mp3() {
        let h = Browser::new();
        let r = h
            .part(
                "media-upload",
                "track.MP3",
                "application/octet-stream",
                b"abc",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "audio/mpeg");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn mp4() {
        let h = Browser::new();
        let r = h
            .part(
                "media-upload",
                "clip.mp4",
                "application/octet-stream",
                b"abc",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "video/mp4");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn webm() {
        let h = Browser::new();
        let r = h
            .part(
                "media-upload",
                "vid.webm",
                "application/octet-stream",
                b"abc",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "video/webm");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn audio() {
        let h = Browser::new();
        let r = h
            .part("media-upload", "a.ogg", "application/octet-stream", b"abc")
            .unwrap();
        assert_eq!(r["mime_type"], "audio/ogg");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn other() {
        let h = Browser::new();
        let r = h
            .part(
                "media-upload",
                "music.amr",
                "application/octet-stream",
                b"abc",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "audio/amr");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn matroska() {
        let h = Browser::new();
        let r = h
            .part(
                "media-upload",
                "sample.mkv",
                "application/octet-stream",
                b"abc",
            )
            .unwrap();
        assert_eq!(r["mime_type"], "video/x-matroska");
        assert_eq!(r["bytes"], 3);
        assert_eq!(fs::read(path(&r)).unwrap(), b"abc")
    }
    #[test]
    fn json() {
        let h = Browser::new();
        let r = h
            .json(
                "media-upload",
                json!({"data_url":"data:audio/mpeg;base64,YWJj","filename":"my track.mp3"}),
            )
            .unwrap();
        assert!(r["name"].as_str().unwrap().ends_with("_my_track.mp3"));
        assert_eq!(r["mime_type"], "audio/mpeg");
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn ambiguous() {
        let h = Browser::new();
        h.part("media-upload", "x.webm", "video/webm", b"x")
            .unwrap();
        assert_eq!(h.probe.get(), 1)
    }
    #[test]
    fn unambiguous() {
        let h = Browser::new();
        h.part("media-upload", "x.wav", "audio/wav", b"x").unwrap();
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn no_name() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "media-upload",
                json!({"data_url":"data:audio/mp3;base64,YQ=="})
            ),
            Err(400)
        )
    }
    #[test]
    fn invalid() {
        let h = Browser::new();
        assert_eq!(
            h.json(
                "media-upload",
                json!({"data_url":"invalid","filename":"x.wav"})
            ),
            Err(400)
        )
    }
    #[test]
    fn image() {
        let h = Browser::new();
        assert_eq!(
            h.part("media-upload", "a.gif", "audio/mpeg", b"x"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn text() {
        let h = Browser::new();
        assert_eq!(
            h.part("media-upload", "a.txt", "audio/mpeg", b"x"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn no_ext() {
        let h = Browser::new();
        assert_eq!(
            h.part("media-upload", "voice", "audio/mpeg", b"x"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn extension() {
        let h = Browser::new();
        assert_eq!(h.part("media-upload", ".mp3", "audio/mpeg", b"x"), Err(400));
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn playlist() {
        let h = Browser::new();
        assert_eq!(
            h.part("media-upload", "a.m3u8", "audio/mpeg", b"x"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
    #[test]
    fn fake() {
        let h = Browser::new();
        assert_eq!(
            h.part("media-upload", "a.mp4.txt", "audio/mpeg", b"x"),
            Err(400)
        );
        assert!(!h.t.0.join("images").exists());
        assert_eq!(h.probe.get(), 0)
    }
}

mod detected {
    use super::*;
    #[test]
    fn audio_mp4() {
        let mut h = Browser::new();
        h.detected = Some(StreamKind::Audio);
        let r = h.part("media-upload", "x.mp4", "audio/wav", b"a").unwrap();
        assert_eq!(r["mime_type"], "audio/mp4");
        assert_eq!(h.probe.get(), 1)
    }
    #[test]
    fn audio_webm() {
        let mut h = Browser::new();
        h.detected = Some(StreamKind::Audio);
        let r = h.part("media-upload", "x.webm", "audio/wav", b"a").unwrap();
        assert_eq!(r["mime_type"], "audio/webm");
        assert_eq!(h.probe.get(), 1)
    }
    #[test]
    fn audio_mkv() {
        let mut h = Browser::new();
        h.detected = Some(StreamKind::Audio);
        let r = h.part("media-upload", "x.mkv", "audio/wav", b"a").unwrap();
        assert_eq!(r["mime_type"], "audio/x-matroska");
        assert_eq!(h.probe.get(), 1)
    }
    #[test]
    fn ogg_video() {
        let mut h = Browser::new();
        h.detected = Some(StreamKind::Video);
        let r = h.part("media-upload", "x.ogg", "audio/wav", b"a").unwrap();
        assert_eq!(r["mime_type"], "video/ogg");
        assert_eq!(h.probe.get(), 1)
    }
    #[test]
    fn video_mp4() {
        let mut h = Browser::new();
        h.detected = Some(StreamKind::Video);
        let r = h.part("media-upload", "x.mp4", "audio/wav", b"a").unwrap();
        assert_eq!(r["mime_type"], "video/mp4");
        assert_eq!(h.probe.get(), 1)
    }
}
#[test]
fn openapi() {
    let h = Browser::new();
    let doc = h.app().openapi();
    for (op, cap) in [
        ("media", CHAT_MEDIA_BODY_MAX_BYTES),
        ("image", CHAT_IMAGE_BODY_MAX_BYTES),
        ("file", CHAT_FILE_BODY_MAX_BYTES),
    ] {
        let post = &doc["paths"][format!("/api/chat/{op}-upload")]["post"];
        assert_eq!(post["x-max-body-bytes"], cap);
        assert_eq!(post["x-auth-required"], true);
        let content = &post["requestBody"]["content"];
        assert_eq!(
            content["multipart/form-data"]["schema"]["required"],
            json!(["file"])
        );
        assert_eq!(content["application/json"].is_object(), op != "file")
    }
}
