use super::{
    client::{link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Host},
    fixture::{append, database, json, params, Connection, Value},
};
pub use amateras_agent::{
    gateway::{
        session_stored_reads::{ReadBinding, TranscriptHost, WithTranscripts, PAGE_BYTES},
        session_transcript_rows::display_row,
    },
    persistence::sqlite::conversation::{
        _store::messages::display_message_count, sessions::roster,
    },
};
use std::cell::Cell;
pub const METHOD: &str = "session.transcript";
pub struct Policy {
    pub binding: ReadBinding,
    pub checks: Cell<usize>,
    pub revoke: bool,
    pub deny: bool,
    pub blocked: String,
}
impl TranscriptHost for Policy {
    fn resolve_read(
        &self,
        _: &AuthorityConnection,
        _: &str,
        _: Option<&str>,
    ) -> ControlResult<ReadBinding> {
        self.checks.set(self.checks.get() + 1);
        if self.deny {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        let mut b = self.binding.clone();
        if self.revoke && self.checks.get() > 1 {
            b.generation += 1;
        }
        Ok(b)
    }
    fn readable(&self, db: &Connection, b: &ReadBinding, id: &str) -> bool {
        id != self.blocked
            && db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND user_id=?)",
                    params![id, b.subject],
                    |r| r.get(0),
                )
                .unwrap_or(false)
    }
}
pub struct View {
    pub host: Host,
    pub db: Connection,
    pub policy: Policy,
}
pub fn view() -> View {
    let db = database();
    let binding = ReadBinding {
        subject: "owner".into(),
        profile: "work".into(),
        logical: "chat".into(),
        target: "root".into(),
        generation: 4,
        running: false,
        inline_images: false,
    };
    let v = View {
        host: Host::default(),
        db,
        policy: Policy {
            binding,
            checks: Cell::new(0),
            revoke: false,
            deny: false,
            blocked: String::new(),
        },
    };
    v.insert("root", "cli", None, json!({}));
    v
}
impl View {
    pub fn insert(&self, id: &str, source: &str, parent: Option<&str>, config: Value) {
        self.db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,user_id,chat_id,parent_session_id,model_config,started_at) VALUES(?,1,'new',0,'{}',?,'owner','local-root',?,?,1)",params![id,source,parent,config.to_string()]).unwrap();
    }
    pub fn child(&self) {
        self.insert(
            "child",
            "subagent",
            Some("root"),
            json!({"_delegate_from":"root","_subagent_id":"helper"}),
        );
        append(
            &self.db,
            "child",
            json!({"role":"assistant","content":"child answer"}),
        );
    }
    pub fn compress(&mut self) {
        self.db
            .execute(
                "UPDATE sessions SET end_reason='compression' WHERE id='root'",
                [],
            )
            .unwrap();
        self.insert("next", "cli", Some("root"), json!({}));
        self.policy.binding.target = "next".into();
    }
    pub fn add(&self, s: &str) {
        append(
            &self.db,
            &self.policy.binding.target,
            json!({"role":"user","content":s}),
        );
    }
    pub fn mount(&mut self) -> WithTranscripts<'_, Host, Policy> {
        WithTranscripts {
            host: &mut self.host,
            owner: &self.policy,
            db: &self.db,
        }
    }
    pub fn send(&mut self, mut p: Value) -> Value {
        if p.get("session_id").is_none() {
            p["session_id"] = json!("chat");
        }
        rpc(&mut link(), &mut self.mount(), METHOD, p)
    }
    pub fn page(&mut self, p: Value) -> Value {
        let r = self.send(p);
        assert!(r["result"]["rows"].is_array(), "{r}");
        r["result"].clone()
    }
    pub fn count(&self) -> usize {
        display_message_count(&self.db, "root").unwrap()
    }
}
pub fn texts(page: &Value) -> Vec<String> {
    page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["text"].as_str().unwrap().to_owned())
        .collect()
}
