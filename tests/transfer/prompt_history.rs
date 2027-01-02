use super::{
    client::{link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Host},
    editor,
    fixture::{json, Value},
};
pub use amateras_agent::{
    agent::redact::carries_credential,
    gateway::{
        session_contract::SessionActor,
        session_prompt_history::{dispatch, History, HistoryHost, HistoryScope},
    },
    tui_gateway::method_ctx::WithPromptHistory,
};
pub use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
pub const LIST: &str = "prompt.history.list";
pub const ADD: &str = "prompt.history.add";
pub const FILE: &str = ".amateras_history";
pub struct Owner {
    pub scope: HistoryScope,
    pub calls: Cell<usize>,
    pub revoke: usize,
    pub deny: bool,
    pub reject: String,
}
impl HistoryHost for Owner {
    fn history_scope(&self, _: &AuthorityConnection) -> ControlResult<HistoryScope> {
        let n = self.calls.get() + 1;
        self.calls.set(n);
        if self.deny {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        let mut scope = self.scope.clone();
        if n >= self.revoke {
            scope.generation += 1;
        }
        Ok(scope)
    }
    fn exclude_prompt(&self, text: &str) -> bool {
        !self.reject.is_empty() && text.contains(&self.reject)
    }
}
pub fn owner(home: PathBuf) -> Owner {
    Owner {
        scope: HistoryScope {
            profile: "work".into(),
            owner: "owner".into(),
            home,
            generation: 1,
            writable: true,
        },
        calls: Cell::new(0),
        revoke: usize::MAX,
        deny: false,
        reject: String::new(),
    }
}
pub struct Panel {
    pub app: editor::App,
    pub owner: Owner,
}
pub fn setup() -> Panel {
    let app = editor::setup();
    let owner = owner(app.dir.join("work"));
    Panel { app, owner }
}
impl Panel {
    pub fn file(&self) -> PathBuf {
        self.owner.scope.home.join(FILE)
    }
    pub fn mount(&mut self) -> WithPromptHistory<'_, Host, Owner> {
        WithPromptHistory {
            host: &mut self.app.host,
            owner: &self.owner,
        }
    }
    pub fn send(&mut self, m: &str, p: Value) -> Value {
        rpc(&mut link(), &mut self.mount(), m, p)
    }
    pub fn add(&mut self, text: &str) -> bool {
        let r = self.send(ADD, json!({"text":text}));
        assert_eq!(r["result"]["ok"], true, "{r}");
        r["result"]["remembered"].as_bool().unwrap()
    }
    pub fn list(&mut self) -> Value {
        let r = self.send(LIST, json!({}));
        assert!(r["result"]["entries"].is_array(), "{r}");
        r["result"]["entries"].clone()
    }
    pub fn seed(&self, text: impl AsRef<[u8]>) {
        fs::write(self.file(), text).unwrap();
    }
    pub fn read(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }
}
pub fn identity() -> SessionActor {
    SessionActor {
        subject: "owner".into(),
        profile_id: "work".into(),
        capabilities: ["session:submit".to_owned()].into(),
        transport_id: "instance".into(),
    }
}
pub fn legacy<'a>(actor: &'a SessionActor, home: &'a Path) -> History<'a> {
    History {
        actor,
        profile: "work",
        home,
        same_owner: &|s| s == "owner",
        profile_matches: &|name, _| name == "work",
        carries_credential: &|s| s == "local-only",
    }
}
