use super::{client::*, fixture::*, reset::*};
pub use amateras_agent::{
    gateway::{
        session_mutation_compress::CompressRequest,
        session_mutations::{compress_session, CompressionOwner},
    },
    persistence::authority::runtime::CompressionRuntime,
    tui_gateway::method_ctx::WithCompression,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};
pub fn setup(
    depth: usize,
    safe: bool,
    turns: usize,
) -> (Rc<Connection>, SQLiteSessionRuntimeRepository, String) {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let uri = format!(
        "file:compact{}?mode=memory&cache=shared",
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let mut copy = Connection::open(&uri).unwrap();
    let source = ready();
    rusqlite::backup::Backup::new(&source, &mut copy)
        .unwrap()
        .step(-1)
        .unwrap();
    let db = Rc::new(copy);
    let mut target = root();
    for i in 0..depth {
        target = format!("tip{i}");
        compress(&db, &target)
    }
    let mut v = saved(&db);
    v["policy"]["config_json"] = json!("{}");
    v["policy"]["safe_mode"] = json!(safe);
    save(&db, &v);
    db.execute("DELETE FROM messages WHERE session_id=?", [&target])
        .unwrap();
    for n in 0..turns {
        for (role, ts) in [("user", 1), ("assistant", 2)] {
            append(
                &db,
                &target,
                json!({"role":role,"message_uid":format!("{role}-{n}"),"timestamp":n*2+ts,"content":format!("{role} {n}")}),
            );
        }
    }
    db.execute(
        "UPDATE sessions SET row_count=? WHERE id=?",
        params![2 * turns, target],
    )
    .unwrap();
    let writer = Connection::open(uri).unwrap();
    writer.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    (db, store(writer), target)
}
#[derive(Default)]
pub struct Engine {
    pub mode: &'static str,
    pub action: &'static str,
    pub checks: Cell<usize>,
    pub denied: Option<usize>,
    pub estimates: RefCell<Vec<usize>>,
    pub head: RefCell<Vec<Value>>,
    pub focus: RefCell<Option<String>>,
    pub target: RefCell<String>,
    pub events: Vec<&'static str>,
    pub during: Option<Box<dyn Fn()>>,
    pub fail_projection: bool,
    pub unowned: bool,
}
impl Handler for Engine {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        !self.unowned && s == root()
    }
    fn call(&mut self, _: &AuthorityConnection, _: &str, _: &Value) -> ControlResult {
        Err(AuthorityRefusal::new("fallback"))
    }
}
impl CompressionOwner for Engine {
    fn authorize_compression(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.checks.set(self.checks.get() + 1);
        if !self.owns(a, sid) || self.denied == Some(self.checks.get()) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn compression_api_mode(&self, _: &str) -> &str {
        self.mode
    }
    fn estimate_context(&self, _: &str, v: &[Value]) -> usize {
        self.estimates.borrow_mut().push(v.len());
        v.len() * 12
    }
    fn summarize(
        &self,
        sid: &str,
        target: &str,
        v: &[Value],
        request: &CompressRequest,
    ) -> Result<Vec<Value>, &'static str> {
        assert_eq!(sid, root());
        self.target.replace(target.to_owned());
        self.head.replace(v.to_vec());
        self.focus.replace(request.focus_topic.clone());
        if let Some(f) = &self.during {
            f()
        }
        let mut m = json!({"role":"user","_compressed_summary":true,"content":"要約","display_kind":"hidden"});
        match self.action {
            "noop" => return Ok(vec![]),
            "plain" => return Ok(vec![json!({"role":"assistant","content":"text"})]),
            "foreign" => m["_row_id"] = json!(1000000),
            "orphan" => m["_projected_orphan"] = json!(true),
            "bad" => m["role"] = json!("system"),
            "assistant" => m["role"] = json!("assistant"),
            "tagged" => m["data_use"] = json!(["local"]),
            "fail" => return Err("provider_failed"),
            "carried" => return Ok(vec![m, v.last().unwrap().clone()]),
            _ => {}
        }
        Ok(vec![m])
    }
    fn finish_compression(&mut self, _: &str, v: Option<&Value>) {
        self.events
            .push(if v.is_some() { "finish" } else { "release" })
    }
    fn refresh_prompt(&mut self, target: &str) {
        assert_eq!(target, *self.target.borrow());
        self.events.push("refresh")
    }
    fn compression_applied(&mut self, _: &str, _: &Value) {
        self.events.push("applied")
    }
    fn restore_after_compression(&mut self, _: &str, _: &Value) -> ControlResult<()> {
        self.events.push("restore");
        if self.fail_projection {
            Err(AuthorityRefusal::new("offline"))
        } else {
            Ok(())
        }
    }
    fn post_compaction(&mut self, _: &str, hook: &Value) {
        assert!(hook["before_tokens"].is_number());
        self.events.push("hook")
    }
}
pub fn request(options: Value) -> Value {
    let mut v = params(options);
    v["operation"] = json!("compress");
    v
}
pub fn run(repo: &SQLiteSessionRuntimeRepository, h: &mut Engine, p: &Value) -> ControlResult {
    compress_session(repo, 4, "work", &actor(&["read", "control"]), p, h)
}
pub fn counters(db: &Connection, sid: &str) -> (i64, i64, i64, i64) {
    db.query_row(
        "SELECT runtime_revision,runtime_generation,revision,row_count FROM sessions WHERE id=?",
        [sid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}
pub fn live(db: &Connection, sid: &str) -> Vec<Value> {
    rows(db, sid)
        .into_iter()
        .filter(|m| m["active"] != 0)
        .collect()
}
