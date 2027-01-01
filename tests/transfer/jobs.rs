use super::{client::*, fixture::*, reset};
pub use amateras_agent::{
    gateway::session_ancillary::{JobOwner, SessionJobs},
    terminal_backends::process_registry::*,
    tools::{process_registry_access::Caller, process_registry_stdin::InputKind},
};
use std::{cell::RefCell, io::Cursor, rc::Rc, time::Duration};
pub type Log = Rc<RefCell<Vec<String>>>;
#[derive(Default)]
pub struct Machine {
    pub rows: Vec<Checkpoint>,
    pub log: Log,
    pub deny: &'static str,
}
impl ProcessHost for Machine {
    fn now(&self) -> u64 {
        9
    }
    fn max_wait(&self) -> Duration {
        Duration::ZERO
    }
    fn authorize(&mut self, _: &Caller, op: Operation<'_>) -> RegistryResult<()> {
        let name = match op {
            Operation::Restore => "restore",
            Operation::List => "list",
            Operation::Kill(_) => "kill",
            _ => panic!("unexpected process effect"),
        };
        if self.deny == name {
            return Err("permission_denied");
        }
        Ok(())
    }
    fn redact(&self, s: &str) -> String {
        s.replace("secret", "***")
    }
    fn spawn(
        &mut self,
        _: &Caller,
        _: &Start<'_>,
    ) -> RegistryResult<(ProcessKey, String, InputKind)> {
        unreachable!()
    }
    fn update(&mut self, _: &ProcessKey, _: Duration) -> RegistryResult<Update> {
        panic!("polling a list must never refresh")
    }
    fn write(&mut self, _: &ProcessKey, _: &[u8]) -> RegistryResult<usize> {
        unreachable!()
    }
    fn close(&mut self, _: &ProcessKey, _: u8) -> RegistryResult<()> {
        unreachable!()
    }
    fn kill(&mut self, k: &ProcessKey) -> RegistryResult<()> {
        assert_eq!(k.generation, 17);
        if self.deny == k.id {
            return Err("refused");
        }
        self.log.borrow_mut().push(k.id.clone());
        Ok(())
    }
    fn save(&mut self, r: &Checkpoint) -> RegistryResult<()> {
        assert!(r.consumed);
        if self.deny == "save" {
            return Err("storage_unavailable");
        }
        self.log.borrow_mut().push(format!("saved:{}", r.key.id));
        Ok(())
    }
    fn recover(&mut self, _: &Caller) -> RegistryResult<Vec<Checkpoint>> {
        Ok(std::mem::take(&mut self.rows))
    }
}
pub fn caller(task: &str, route: &str) -> Caller {
    Caller {
        task_id: task.into(),
        session_key: route.into(),
        sandbox_key: "sandbox".into(),
    }
}
pub fn row(id: &str, owner: &str, key: &str, exited: bool) -> Checkpoint {
    Checkpoint {
        key: ProcessKey {
            id: id.into(),
            pid: Some(1),
            generation: 17,
        },
        owner: caller(owner, key),
        task_id: owner.into(),
        command: "secret実行".into(),
        started_at: 5,
        total_output_chars: 6,
        output: "secret".into(),
        exit: exited.then(|| Exit {
            code: Some(2),
            reason: "done".into(),
            source: Some("host".into()),
        }),
        notify_on_complete: false,
        consumed: false,
        handoff_note: None,
        input: InputKind::Closed,
    }
}
#[derive(Default)]
pub struct Owner {
    pub after_pending: Option<fn(&mut Owner)>,
    pub tree: Option<amateras_agent::agent::subagents::registry::SpawnTree>,
    pub target: String,
    pub route: String,
    pub records: Vec<Value>,
    pub events: Vec<String>,
    pub result: &'static str,
    pub bytes: Vec<u8>,
}
pub fn child(name: &str, owner: &str) -> Value {
    json!({"store_key":"database","subagent_id":name,"owner_agent_session_id":owner,"accepting_steer":true,"status":"running","generation":12,"started_at":4,"agent":{"session_id":format!("private-{name}"),"token":"sensitive"}})
}
impl JobOwner for Owner {
    type Transcript = Cursor<Vec<u8>>;
    fn route_target(&self, r: &str) -> Option<&str> {
        (r == self.route).then_some(&self.target)
    }
    fn spawn_tree(&self) -> Option<&amateras_agent::agent::subagents::registry::SpawnTree> {
        self.tree.as_ref()
    }
    fn records(&self) -> &[Value] {
        &self.records
    }
    fn transcript(&mut self, r: &Value) -> Option<Self::Transcript> {
        self.events
            .push(format!("open:{}", r["subagent_id"].as_str().unwrap()));
        (self.result != "missing").then(|| Cursor::new(self.bytes.clone()))
    }
    fn steer(&mut self, r: &Value, m: &str) -> ControlResult<bool> {
        assert_eq!(r["generation"], 12);
        self.events
            .push(format!("steer:{}:{m}", r["subagent_id"].as_str().unwrap()));
        Ok(self.result != "closed")
    }
    fn interrupt(&mut self, r: &Value) -> ControlResult<bool> {
        assert_eq!(r["generation"], 12);
        self.events
            .push(format!("interrupt:{}", r["subagent_id"].as_str().unwrap()));
        Ok(self.result != "closed")
    }
    fn stop_pending(&mut self, t: &str, id: &str) -> Option<bool> {
        assert_eq!(self.target, t);
        self.events.push(format!("pending:{id}"));
        if let Some(f) = self.after_pending.take() {
            f(self)
        }
        match self.result {
            "recorded" => Some(true),
            "storage" => None,
            "changed" => {
                self.target = "next".into();
                Some(true)
            }
            "race" | "race_error" => {
                self.records.push(child(id, t));
                (self.result == "race").then_some(false)
            }
            _ => Some(false),
        }
    }
    fn stop_background(&mut self, r: &str, t: &str) -> ControlResult<usize> {
        assert_eq!((r, t), (self.route.as_str(), self.target.as_str()));
        self.events.push("stop".into());
        Ok(3)
    }
    fn finished(&self, ids: &[String]) -> ControlResult<(Vec<Value>, Vec<Value>)> {
        assert_eq!(ids.last(), Some(&self.target));
        if self.result == "storage" {
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        Ok((
            vec![json!({"delegation_id":"one","status":"failed","error":"unknown"})],
            ids.iter()
                .enumerate()
                .map(|(i, s)| json!({"delegation_id":s,"task_index":i,"status":"completed"}))
                .collect(),
        ))
    }
}
pub struct Work {
    pub db: Connection,
    pub route: String,
    pub caller: Caller,
    pub owner: Owner,
    pub sid: String,
    pub local: bool,
    pub reg: ProcessRegistry<Machine>,
    pub log: Log,
}
impl Work {
    pub fn new(depth: usize, rows: Vec<Checkpoint>, deny: &'static str) -> Self {
        let db = reset::ready();
        let mut target = root();
        for i in 0..depth {
            target = format!("tip{i}");
            reset::compress(&db, &target);
        }
        let route = reset::route();
        let user = caller(&root(), &route);
        let log = Log::default();
        let mut reg = ProcessRegistry::new(
            Machine {
                rows,
                log: log.clone(),
                deny,
            },
            &json!({}),
        );
        reg.restore(&user).unwrap();
        let owner = Owner {
            route: route.clone(),
            target,
            ..Owner::default()
        };
        Self {
            db,
            route,
            owner,
            caller: user,
            local: true,
            sid: root(),
            reg,
            log,
        }
    }
    pub fn scope(&mut self) -> SessionJobs<'_, Machine, Owner> {
        SessionJobs {
            db: &self.db,
            profile: "work",
            subject: "owner",
            session: &self.sid,
            route: &self.route,
            local: self.local,
            managed: false,
            store_key: "database",
            agent_session: Some("live"),
            caller: &self.caller,
            registry: &mut self.reg,
            owner: &mut self.owner,
        }
    }
    pub fn send(&mut self, m: &str, mut p: Value) -> Value {
        let mut t = link();
        let r = rpc(
            &mut t,
            &mut Host::default(),
            "session.resume",
            json!({"session_id":root()}),
        );
        assert!(r["error"].is_null(), "{r}");
        p["session_id"] = json!(root());
        rpc(&mut t, &mut self.scope(), m, p)
    }
}
