use super::{
    client::{link, rpc, AuthorityConnection, Host},
    fixture::{json, Value},
};
pub use amateras_agent::{
    gateway::hosted_room_attachments::encode_content_base64 as encode,
    tui_gateway::methods_profiles::*,
};
use std::{
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};
pub use std::{fs, path::PathBuf};
pub const SET: &str = "profiles.set_asset";
pub const GET: &str = "profiles.get_asset";
pub const EDIT: &str = "profiles.configure";
pub const INFO: &str = "profiles.describe";
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nabc";
pub const JPG: &[u8] = b"\xff\xd8\xffxyz";
pub const WEBP: &[u8] = b"RIFF1234WEBP";
pub struct Backend {
    pub b: Binding,
    pub checks: Cell<usize>,
    pub revoke: usize,
    pub cfg: Value,
    pub skills: Vec<String>,
    pub tools: Vec<Value>,
    pub pinned: bool,
    pub writes: Cell<usize>,
    pub change: bool,
    pub lossy: bool,
}
impl ProfileHost for Backend {
    fn binding(&self, _: &AuthorityConnection, _: &str) -> Result<Binding, Failure> {
        let n = self.checks.get() + 1;
        self.checks.set(n);
        let mut b = self.b.clone();
        if n >= self.revoke {
            b.generation += 1;
        }
        Ok(b)
    }
    fn inventory(&self, _: &Binding) -> Result<Inventory, Failure> {
        Ok(Inventory {
            config: self.cfg.clone(),
            skills: self.skills.clone(),
            toolsets: self.tools.clone(),
            pinned: self.pinned,
        })
    }
    fn decode_yaml(&self, text: &str) -> Reply {
        serde_json::from_str(text).map_err(|_| Failure::Configure)
    }
    fn encode_yaml(&self, doc: &Value) -> Result<String, Failure> {
        self.writes.set(self.writes.get() + 1);
        if self.change {
            fs::write(self.b.home.join("profile.yaml"), r#"{"concurrent":true}"#).unwrap();
        }
        Ok(if self.lossy {
            "{}".into()
        } else {
            doc.to_string()
        })
    }
}
pub struct App {
    pub host: Host,
    pub backend: Backend,
    pub dir: PathBuf,
}
impl Drop for App {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
pub fn setup() -> App {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tmp");
    fs::create_dir_all(&tmp).unwrap();
    let dir = loop {
        let d = tmp.join(format!(
            "profile-editor-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&d) {
            Ok(()) => break d,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    };
    let home = dir.join("work");
    fs::create_dir(&home).unwrap();
    App {
        dir,
        host: Host::default(),
        backend: Backend {
            b: Binding {
                subject: "owner".into(),
                profile: "work".into(),
                home,
                generation: 1,
                writable: true,
            },
            checks: Cell::new(0),
            revoke: usize::MAX,
            cfg: json!({}),
            tools: vec![],
            skills: vec![],
            pinned: false,
            writes: Cell::new(0),
            change: false,
            lossy: false,
        },
    }
}
pub fn upload(bytes: &[u8]) -> Value {
    json!({"data":encode(bytes)})
}
pub fn patch(ui: Value, expected: Value) -> Value {
    json!({"ui_meta":ui,"ui_meta_expected_revisions":expected})
}
impl App {
    pub fn mount(&mut self) -> WithProfiles<'_, Host, Backend> {
        WithProfiles {
            host: &mut self.host,
            profiles: &mut self.backend,
        }
    }
    pub fn path(&self, file: &str) -> PathBuf {
        self.dir.join("work").join(file)
    }
    pub fn seed(&self, doc: Value) {
        fs::write(self.path("profile.yaml"), doc.to_string()).unwrap();
    }
    pub fn doc(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path("profile.yaml")).unwrap()).unwrap()
    }
    pub fn send(&mut self, m: &str, mut p: Value) -> Value {
        if p.get("name").is_none() {
            p["name"] = json!("work");
        }
        rpc(&mut link(), &mut self.mount(), m, p)
    }
    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        let r = self.send(m, p);
        assert!(r.get("result").is_some(), "{r}");
        r["result"].clone()
    }
    pub fn fail(&mut self, m: &str, p: Value, code: i32, reason: &str) {
        let r = self.send(m, p);
        assert_eq!(r["error"]["code"], code, "{r}");
        assert_eq!(r["error"]["message"], reason, "{r}");
        assert!(!r.to_string().contains(self.dir.to_str().unwrap()));
    }
    pub fn denied(&mut self, m: &str, p: Value) {
        self.fail(m, p, 4001, "permission_denied");
    }
    pub fn edit(&mut self, p: Value) -> Value {
        self.ok(EDIT, p)
    }
    pub fn no_temp(&self) {
        for dir in [self.path(""), self.path("assets")] {
            if dir.is_dir() {
                for item in fs::read_dir(dir).unwrap() {
                    assert!(!item
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .ends_with(".tmp"));
                }
            }
        }
    }
}
