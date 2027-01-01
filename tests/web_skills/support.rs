#[path = "root.rs"]
mod root;
use amateras_agent::{
    agent::skill_utils::Roots,
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_deps::Host,
        web_routers::skills::{SkillLibrary, SkillProfile, SkillSettings},
        web_server_app::{App, Request},
    },
};
pub use root::Root;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::PathBuf,
};
pub struct Library {
    pub root: Root,
    pub settings: RefCell<Value>,
    pub fail: Cell<bool>,
    pub changes: Cell<usize>,
}
impl SkillSettings for Library {
    fn load(&self) -> Result<Value, u16> {
        Ok(self.settings.borrow().clone())
    }
    fn replace(&self, previous: &Value, next: &Value) -> Result<(), u16> {
        if self.fail.get() {
            return Err(503);
        }
        if *self.settings.borrow() != *previous {
            return Err(409);
        }
        self.settings.replace(next.clone());
        Ok(())
    }
    fn invalidate(&self) {
        self.changes.set(self.changes.get() + 1)
    }
}
impl Library {
    pub fn new() -> Self {
        let root = Root::new();
        std::fs::create_dir(root.0.join("skills")).unwrap();
        Self {
            root,
            settings: RefCell::new(json!({})),
            fail: Cell::new(false),
            changes: Cell::new(0),
        }
    }
    pub fn dir(&self) -> PathBuf {
        self.root.0.join("skills")
    }
    pub fn add(&self, rel: &str, name: &str) -> PathBuf {
        self.root.write(
            &format!("skills/{rel}/SKILL.md"),
            format!("---\nname: {name}\ndescription: Example {name}\n---\nBody of {rel}"),
        );
        self.dir().join(rel)
    }
    pub fn profile(&self) -> SkillProfile<'_> {
        SkillProfile::new(Roots::local(self.dir()), self)
    }
    pub fn host(&self) -> SkillLibrary<'_> {
        SkillLibrary {
            profiles: BTreeMap::from([("default".into(), self.profile())]),
            default_profile: "default",
            writable: true,
        }
    }
}
pub fn request(
    h: &impl Host,
    method: &str,
    path: &str,
    profile: Option<&str>,
    body: Value,
) -> Result<Value, u16> {
    let origin = "https://app.example";
    let user = Principal {
        user: "owner".into(),
        provider: "local".into(),
        profile: profile.map(str::to_owned),
        source: Source::Session,
        local_owner: true,
    };
    let bytes = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    App::new(origin, "", 65536, "webapp").unwrap().dispatch(
        Request {
            method,
            target: &format!("/api/skills{path}"),
            host: "app.example",
            origin: Some(origin),
            length: None,
            content_type: (!bytes.is_empty()).then_some("application/json"),
            principal: Some(&user),
        },
        bytes.as_bytes(),
        h,
    )
}
pub fn get(h: &impl Host, path: &str) -> Result<Value, u16> {
    request(h, "GET", path, None, Value::Null)
}
pub fn put(h: &impl Host, path: &str, body: Value) -> Result<Value, u16> {
    request(h, "PUT", path, None, body)
}
