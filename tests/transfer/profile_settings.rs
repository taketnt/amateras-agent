use super::{
    client::{link, rpc, AuthorityConnection},
    editor::{self, Binding, Failure, Inventory, ProfileHost, Reply, Settings, WithProfiles, EDIT},
    fixture::Value,
};
pub use amateras_agent::{
    hermes_cli::{
        config_backend::{parse, read_config_doc},
        model_selection_guards::SelectionContext,
        profile_provision::ModelCatalog,
    },
    tools::toolsets::{Toolset, Toolsets},
};
pub use std::fs;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};
pub struct Runtime {
    pub base: Binding,
    pub settings: Settings,
    pub approve: bool,
    pub approvals: RefCell<Vec<(Value, Value)>>,
    pub race: bool,
    pub retire: bool,
    pub stale: Cell<bool>,
    pub mounted: bool,
}
impl ProfileHost for Runtime {
    fn binding(&self, _: &AuthorityConnection, _: &str) -> Result<Binding, Failure> {
        let mut b = self.base.clone();
        if self.stale.get() {
            b.generation += 1;
        }
        Ok(b)
    }
    fn inventory(&self, b: &Binding) -> Result<Inventory, Failure> {
        Ok(Inventory {
            config: read_config_doc(&b.home).map_err(|_| Failure::Describe)?,
            ..Default::default()
        })
    }
    fn settings(&self, _: &Binding) -> Result<Option<Settings>, Failure> {
        Ok(self.mounted.then(|| self.settings.clone()))
    }
    fn approve_settings(&self, b: &Binding, old: &Value, next: &Value) -> bool {
        self.approvals
            .borrow_mut()
            .push((old.clone(), next.clone()));
        if self.race {
            fs::write(b.home.join("config.yaml"), "other: changed\n").unwrap();
        }
        if self.retire {
            self.stale.set(true);
        }
        self.approve
    }
    fn decode_yaml(&self, text: &str) -> Reply {
        parse(text).map_err(|_| Failure::Configure)
    }
    fn encode_yaml(&self, doc: &Value) -> Result<String, Failure> {
        Ok(doc.to_string())
    }
}
pub struct Panel {
    pub app: editor::App,
    pub runtime: Runtime,
}
pub fn setup() -> Panel {
    let app = editor::setup();
    let base = app.backend.b.clone();
    let mut settings = Settings {
        groups: Toolsets::builtin(),
        builtin: ["web", "file"].map(String::from).into(),
        ..Default::default()
    };
    settings.models.insert(
        "anthropic".into(),
        ModelCatalog {
            ids: ["alpha", "beta", "alpha-contributor"]
                .map(String::from)
                .into(),
            base_url: None,
        },
    );
    Panel {
        app,
        runtime: Runtime {
            base,
            settings,
            approve: true,
            approvals: RefCell::default(),
            race: false,
            retire: false,
            stale: Cell::new(false),
            mounted: true,
        },
    }
}
impl Panel {
    pub fn path(&self) -> PathBuf {
        self.app.path("config.yaml")
    }
    pub fn seed(&self, raw: &str) {
        fs::write(self.path(), raw).unwrap();
    }
    pub fn config(&self) -> Value {
        read_config_doc(&self.runtime.base.home).unwrap()
    }
    pub fn send(&mut self, m: &str, mut p: Value) -> Value {
        p["name"] = Value::String("work".into());
        let mut host = WithProfiles {
            host: &mut self.app.host,
            profiles: &mut self.runtime,
        };
        rpc(&mut link(), &mut host, m, p)
    }
    pub fn edit(&mut self, p: Value) -> Value {
        let r = self.send(EDIT, p);
        assert!(r.get("result").is_some(), "{r}");
        r["result"].clone()
    }
    pub fn error(&mut self, p: Value, reason: &str) {
        let r = self.send(EDIT, p);
        assert_eq!(r["error"]["message"], reason, "{r}");
        assert!(!r.to_string().contains(self.app.dir.to_str().unwrap()));
    }
    pub fn applied(&mut self, p: Value, key: &str, want: bool) {
        let v = self.edit(p);
        assert_eq!(v["applied"][key], want, "{v}");
        assert_eq!(v["ok"], want, "{v}");
    }
    pub fn context(&mut self, n: u64, name: &str) {
        self.runtime.settings.contexts.push(SelectionContext {
            context_tokens: n,
            current_model: Some(name.into()),
        });
    }
    pub fn lock(&mut self, path: &str) {
        self.runtime.settings.locks.insert(path.into());
    }
    pub fn count(&self) -> usize {
        self.runtime.approvals.borrow().len()
    }
}
