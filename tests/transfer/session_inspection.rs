use super::{
    client::{link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Host},
    editor,
    fixture::{append, database, json, params, root, Connection, Value},
};
pub use amateras_agent::{
    gateway::{
        session_stored_reads::{ReadBinding, TranscriptHost},
        session_tui_ops::InspectionHost,
        session_usage::UsageReading,
    },
    persistence::sqlite::conversation::_store::usage::ensure_usage_schema,
    tui_gateway::method_ctx::WithInspection,
};
pub use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
pub const STATS: &str = "session.stats";
pub const EXPORT: &str = "session.export";
pub const TREES: &str = "session.worktrees";
pub const ACCOUNT: &str = "session.account_usage";
pub struct Owner {
    pub b: ReadBinding,
    pub checks: Cell<usize>,
    pub deny: bool,
    pub revoke: bool,
    pub blocked: String,
    pub roots: Vec<PathBuf>,
    pub usage: UsageReading,
    pub lines: Vec<String>,
    pub allow: bool,
    pub mask_only: bool,
    pub mask_error: bool,
}
impl TranscriptHost for Owner {
    fn resolve_read(
        &self,
        _: &AuthorityConnection,
        _: &str,
        _: Option<&str>,
    ) -> ControlResult<ReadBinding> {
        let mut b = self.b.clone();
        self.checks.set(self.checks.get() + 1);
        if self.deny {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        if self.revoke && self.checks.get() > 1 {
            b.generation += 1;
        }
        Ok(b)
    }
    fn readable(&self, db: &Connection, _: &ReadBinding, s: &str) -> bool {
        s != self.blocked
            && db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
                    [s],
                    |r| r.get(0),
                )
                .unwrap_or(false)
    }
}
impl InspectionHost for Owner {
    fn checkout_roots(&self, _: &ReadBinding) -> Vec<PathBuf> {
        self.roots.clone()
    }
    fn account_lines(&self, _: &ReadBinding) -> ControlResult<Vec<String>> {
        Ok(self.lines.clone())
    }
    fn usage(&self, _: &ReadBinding) -> ControlResult<UsageReading> {
        let u = &self.usage;
        Ok(UsageReading {
            agent: u.agent.clone(),
            active_subagents: u.active_subagents,
            anchored_tokens: u.anchored_tokens,
            carried_compressions: u.carried_compressions,
            warm_until: u.warm_until,
        })
    }
    fn allow_export(&self, _: &ReadBinding, redact: bool) -> bool {
        self.allow && (!self.mask_only || redact)
    }
    fn redact(&self, _: &ReadBinding, text: &str) -> Option<String> {
        (!self.mask_error).then(|| text.replace("PRIVATE", "masked"))
    }
}
pub struct Panel {
    pub app: editor::App,
    pub db: Connection,
    pub owner: Owner,
}
pub fn setup() -> Panel {
    let app = editor::setup();
    let db = database();
    ensure_usage_schema(&db).unwrap();
    let b = ReadBinding {
        subject: "owner".into(),
        profile: "work".into(),
        logical: root(),
        target: root(),
        generation: 4,
        running: false,
        inline_images: false,
    };
    let owner = Owner {
        b,
        checks: Cell::new(0),
        deny: false,
        revoke: false,
        blocked: String::new(),
        roots: vec![app.dir.clone()],
        usage: UsageReading::default(),
        lines: vec![],
        allow: true,
        mask_only: false,
        mask_error: false,
    };
    Panel { app, db, owner }
}
impl Panel {
    pub fn mount(&mut self) -> WithInspection<'_, Host, Owner> {
        WithInspection {
            host: &mut self.app.host,
            db: &self.db,
            owner: &self.owner,
        }
    }
    pub fn send(&mut self, method: &str, mut p: Value) -> Value {
        let mut t = link();
        let mut h = self.mount();
        if method != TREES {
            let r = rpc(
                &mut t,
                &mut h,
                "session.resume",
                json!({"session_id":root()}),
            );
            assert!(r.get("result").is_some(), "{r}");
        }
        if p.get("session_id").is_none() {
            p["session_id"] = json!(root());
        }
        rpc(&mut t, &mut h, method, p)
    }
    pub fn result(&mut self, m: &str, p: Value) -> Value {
        let r = self.send(m, p);
        assert!(r.get("result").is_some(), "{r}");
        r["result"].clone()
    }
    pub fn add(&self, v: Value) {
        append(&self.db, &self.owner.b.target, v);
    }
    pub fn config(&self, entries: Value) {
        self.db
            .execute(
                "UPDATE sessions SET model_config=? WHERE id=?",
                params![
                    json!({"_worktrees":entries}).to_string(),
                    self.owner.b.target
                ],
            )
            .unwrap();
    }
    pub fn rows(&mut self) -> Value {
        self.result(TREES, json!({}))["worktrees"].clone()
    }
    pub fn checkout(&self, name: &str) -> PathBuf {
        let dir = self.app.dir.join(name);
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        dir
    }
    pub fn rotate(&mut self) {
        self.db
            .execute(
                "UPDATE sessions SET end_reason='compression' WHERE id=?",
                [root()],
            )
            .unwrap();
        self.db.execute("INSERT INTO sessions(id,source,revision,phase,row_count,todos,parent_session_id,title) VALUES('next','cli',0,'new',0,'{}',?,'next')",[root()]).unwrap();
        self.owner.b.target = "next".into();
    }
}
