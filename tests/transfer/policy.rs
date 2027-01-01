use super::{client::*, compaction, fixture::*, reset};
pub use amateras_agent::{
    gateway::{
        session_mutations::{policy_session, EditorSelection, PolicyOwner, PolicyReferences},
        session_policy::{surface, PolicyResult},
    },
    persistence::{
        authority::runtime::PolicyRuntime, sqlite::authority::_runtime_picks::DEFERRED_PICK_PREFIX,
    },
    tui_gateway::method_ctx::WithPolicy,
};
use std::{cell::RefCell, path::Path, rc::Rc};
pub fn ready(
    depth: usize,
    source: &str,
    bypass: bool,
) -> (Rc<Connection>, SQLiteSessionRuntimeRepository, String) {
    let (db, repo, target) = compaction::setup(depth, false, 3);
    let mut state = reset::saved(&db);
    let cfg = json!({"model":{"provider":"old","default":"chosen","base_url":"https://old.invalid","context_length":2048,"api_mode":"old","key_env":"OLD","extra":"preserved"},"agent":{"reasoning_overrides":{"first":"low"},"reasoning_effort":"low"}});
    state["policy"] = json!({"source":source,"platform":surface(source),"model":"chosen","toolsets":["base"],"config_json":cfg.to_string(),"ignore_user_config":bypass,"cwd":env!("CARGO_MANIFEST_DIR"),"request_json":"{}","terminal_json":"{\"KEEP\":\"yes\"}","credential_ref":"old-ref","config_secret_ref":"old-config","edit_approval_policy":"ask"});
    reset::save(&db, &state);
    (db, repo, target)
}
pub fn stored(db: &Connection) -> Value {
    reset::saved(db)["policy"].take()
}
pub fn config(db: &Connection) -> Value {
    serde_json::from_str(stored(db)["config_json"].as_str().unwrap()).unwrap()
}
pub fn command(op: &str, payload: Value) -> Value {
    let mut p = params(payload);
    p["operation"] = json!(op);
    p
}
pub fn server(name: &str, key: &str) -> Value {
    json!({"type":"http","name":name,"url":"https://local.invalid/","headers":[{"name":"X-Private","value":key}]})
}
pub fn standard(op: &str) -> Value {
    command(
        op,
        match op {
            "model" => json!({"model":"next"}),
            "reasoning" => json!({"effort":"high"}),
            "workspace" => json!({"cwd":"gateway"}),
            "edit_policy" => json!({"policy":"session"}),
            "editor_mcp" => json!({"mcp_servers":[server("one","private-token")]}),
            _ => json!({}),
        },
    )
}
#[derive(Default)]
pub struct Owner {
    pub calls: RefCell<Vec<&'static str>>,
    pub events: Vec<&'static str>,
    pub deny: Option<usize>,
    pub fail: &'static str,
    pub persistent: bool,
    pub warnings: Vec<Value>,
    pub route: Option<Value>,
    pub installed: Option<Value>,
    pub connected: Option<Vec<usize>>,
    pub schemas: Vec<Value>,
    pub git: (Option<String>, Option<String>),
    pub published: Value,
    pub during: Option<Box<dyn Fn()>>,
    pub revoked: bool,
}
impl Owner {
    pub fn times(&self, s: &str) -> usize {
        self.calls.borrow().iter().filter(|c| **c == s).count()
    }
    fn mark(&self, s: &'static str) -> PolicyResult<()> {
        self.calls.borrow_mut().push(s);
        if self.fail == s {
            Err("runtime_coordination_required")
        } else {
            Ok(())
        }
    }
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        !self.revoked && s == root()
    }
    fn call(&mut self, _: &AuthorityConnection, _: &str, _: &Value) -> ControlResult {
        Err(AuthorityRefusal::new("fallback"))
    }
}
impl PolicyOwner for Owner {
    fn authorize_policy(&self, a: &AuthorityConnection, sid: &str, _: &str) -> ControlResult<()> {
        self.calls.borrow_mut().push("check");
        if !self.owns(a, sid) || self.deny == Some(self.times("check")) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn profile_config(&self) -> PolicyResult<Value> {
        self.mark("profile")?;
        Ok(
            json!({"model":{"default":"profile-default","provider":"local"},"agent":{"reasoning_effort":"medium","reasoning_overrides":{"new":"max"}}}),
        )
    }
    fn resolve_model(
        &self,
        _: &str,
        pick: &Value,
        _: &Value,
    ) -> PolicyResult<(Value, Vec<Value>, bool)> {
        self.mark("model")?;
        Ok((self.route.clone().unwrap_or_else(||json!({"new_model":pick["model"],"target_provider":pick["provider"].as_str().unwrap_or("local"),"context_length":4096})),self.warnings.clone(),self.persistent))
    }
    fn supports_persistent(&self, _: &str) -> bool {
        self.calls.borrow_mut().push("support");
        self.persistent
    }
    fn workspace_home(&self) -> &Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }
    fn workspace_base(&self) -> &Path {
        self.workspace_home()
    }
    fn probe_workspace(&self, path: &Path) -> PolicyResult<(Option<String>, Option<String>)> {
        assert!(path.is_dir());
        self.mark("probe")?;
        Ok(self.git.clone())
    }
    fn discover_editor(
        &self,
        _: &str,
        servers: &PrivateServers,
        cwd: &Path,
    ) -> PolicyResult<EditorSelection> {
        self.mark("discover")?;
        assert!(cwd.is_absolute());
        let n = servers.transports().as_array().unwrap().len();
        Ok(EditorSelection {
            connected: self
                .connected
                .clone()
                .unwrap_or_else(|| (0..n).collect())
                .into_iter()
                .collect(),
            schemas: self.schemas.clone(),
        })
    }
    fn rebind_policy(&self, _: &str, _: &Value, next: &Value) -> PolicyResult<PolicyReferences> {
        self.mark("bind")?;
        assert!(next["credential_ref"].is_null() && next["config_secret_ref"].is_null());
        if let Some(f) = &self.during {
            f()
        }
        Ok(PolicyReferences {
            credential: Some("bound".into()),
            config: Some("config-bound".into()),
        })
    }
    fn finish_policy(&mut self, _: &str, committed: bool) {
        self.events
            .push(if committed { "commit" } else { "release" })
    }
    fn install_editor(&mut self, _: &str, servers: PrivateServers) -> ControlResult<()> {
        self.events.push("install");
        if self.fail == "install" {
            return Err(AuthorityRefusal::new("offline"));
        }
        self.installed = Some(servers.transports().clone());
        Ok(())
    }
    fn drop_terminal(&mut self, _: &str) {
        self.events.push("terminal")
    }
    fn publish_policy(&mut self, _: &str, v: &Value, evict: bool) -> ControlResult<()> {
        self.events.push(if evict { "evict" } else { "retain" });
        if self.fail == "publish" {
            return Err(AuthorityRefusal::new("offline"));
        }
        self.published = v.clone();
        Ok(())
    }
    fn clear_reasoning(&mut self, _: &str) {
        self.events.push("reasoning")
    }
    fn clear_workspace(&mut self, _: &str) {
        self.events.push("workspace")
    }
    fn resume_queue(&mut self, _: &str) {
        self.events.push("schedule")
    }
    fn publish_info(&mut self, _: &str) {
        self.events.push("info")
    }
    fn policy_updated(&mut self, _: &str, _: &Value) {
        self.events.push("update")
    }
}
pub fn run(repo: &SQLiteSessionRuntimeRepository, h: &mut Owner, p: &Value) -> ControlResult {
    policy_session(repo, 4, "work", &actor(&["read", "control"]), p, h)
}
pub fn deferred(db: &Connection) -> Value {
    let raw: Option<String> = db
        .query_row(
            "SELECT (SELECT value FROM state_meta WHERE key=?)",
            [format!("{DEFERRED_PICK_PREFIX}{}", root())],
            |r| r.get(0),
        )
        .unwrap();
    raw.map_or(Value::Null, |s| serde_json::from_str(&s).unwrap())
}
pub fn stage(db: &Connection, v: Value) {
    db.execute(
        "INSERT INTO state_meta VALUES(?,?)",
        params![format!("{DEFERRED_PICK_PREFIX}{}", root()), v.to_string()],
    )
    .unwrap();
}
