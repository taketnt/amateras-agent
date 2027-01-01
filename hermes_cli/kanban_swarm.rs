//! Atomic swarm topology on the existing Kanban board. No worker is launched here.
use super::{kanban_db as kb, kanban_db_connect::check_write};
use crate::cron::jobs_time::now_epoch;
use rusqlite::{params, Connection, Error, Result, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};

pub const BLACKBOARD_PREFIX: &str = "[swarm:blackboard] ";
const SUMMARY: &str = "Swarm topology planned; root remains the shared blackboard.";
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct SwarmWorkerSpec {
    pub profile: String,
    pub title: String,
    pub body: String,
    pub skills: Vec<String>,
    pub priority: i64,
    pub max_runtime_seconds: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmCreated {
    pub root_id: String,
    pub worker_ids: Vec<String>,
    pub verifier_id: String,
    pub synthesizer_id: String,
}
impl SwarmCreated {
    pub fn as_dict(&self) -> Value {
        json!({"root_id":self.root_id,"worker_ids":self.worker_ids,"verifier_id":self.verifier_id,"synthesizer_id":self.synthesizer_id})
    }
    fn recover(root: &str, v: &Value) -> Option<Self> {
        let id = |x: &Value| match x {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) if n.as_f64() != Some(0.0) => Some(n.to_string()),
            _ => None,
        };
        let worker_ids: Vec<_> = v["worker_ids"].as_array()?.iter().filter_map(id).collect();
        if worker_ids.is_empty() {
            return None;
        }
        Some(Self {
            root_id: root.into(),
            worker_ids,
            verifier_id: id(&v["verifier_id"])?,
            synthesizer_id: id(&v["synthesizer_id"])?,
        })
    }
}
pub struct SwarmOptions<'a> {
    pub root_title: Option<&'a str>,
    pub verifier_title: &'a str,
    pub synthesizer_title: &'a str,
    pub tenant: Option<&'a str>,
    pub created_by: &'a str,
    pub workspace_kind: Option<&'a str>,
    pub workspace_path: Option<&'a str>,
    pub priority: i64,
    pub idempotency_key: Option<&'a str>,
}
impl Default for SwarmOptions<'_> {
    fn default() -> Self {
        Self {
            root_title: None,
            verifier_title: "Verify swarm outputs",
            synthesizer_title: "Synthesize swarm outputs",
            tenant: None,
            created_by: "swarm-orchestrator",
            workspace_kind: None,
            workspace_path: None,
            priority: 0,
            idempotency_key: None,
        }
    }
}
/// Only the board's existing task creation policy may insert cards.
/// The host must use tx for every row and link, and defer side effects until commit.
pub trait SwarmHost {
    fn create_task(&mut self, tx: &Transaction<'_>, request: &Value) -> Result<String>;
    fn task_completed(&mut self, root_id: &str, assignee: Option<&str>, run_id: i64, summary: &str);
}
fn required<'a>(v: &'a str, key: &str) -> Result<&'a str> {
    let s = v.trim();
    if s.is_empty() {
        return Err(Error::InvalidParameterName(format!("{key} is required")));
    }
    Ok(s)
}
pub fn parse_worker_arg(raw: &str) -> Result<SwarmWorkerSpec> {
    let mut parts = raw.splitn(3, ':').map(str::trim);
    let profile = parts.next().unwrap_or("");
    let title = parts.next().ok_or_else(|| {
        Error::InvalidParameterName(
            "worker must be profile:title or profile:title:skill,skill".into(),
        )
    })?;
    let skills = parts
        .next()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(String::from)
        .collect();
    Ok(SwarmWorkerSpec {
        profile: profile.into(),
        title: title.into(),
        body: title.into(),
        skills,
        ..Default::default()
    })
}
fn comment(key: &str, value: &Value) -> Result<String> {
    Ok(format!(
        "{BLACKBOARD_PREFIX}{}",
        json!({"key":required(key,"key")?,"value":value})
    ))
}
pub fn post_blackboard_update(
    db: &mut Connection,
    root: &str,
    author: &str,
    key: &str,
    value: &Value,
) -> Result<i64> {
    check_write(db)?;
    required(root, "root_id")?;
    kb::add_comment(
        db,
        root,
        required(author, "author")?,
        &comment(key, value)?,
        now_epoch() as i64,
    )
}
pub fn latest_blackboard(db: &Connection, root: &str) -> Result<Value> {
    let mut merged = Map::new();
    let mut authors = Map::new();
    for row in kb::list_comments(db, root)? {
        let Some(body) = row.body.strip_prefix(BLACKBOARD_PREFIX) else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<Value>(body) else {
            continue;
        };
        let Some(key) = payload["key"].as_str().filter(|k| !k.is_empty()) else {
            continue;
        };
        merged.insert(key.into(), payload["value"].clone());
        authors.insert(key.into(), Value::String(row.author));
    }
    if !authors.is_empty() {
        merged.insert("_authors".into(), Value::Object(authors));
    }
    Ok(Value::Object(merged))
}
fn activate_root_inline(
    tx: &Transaction<'_>,
    created: &SwarmCreated,
    goal: &str,
    now: i64,
) -> Result<i64> {
    let root = &created.root_id;
    if tx.execute("UPDATE tasks SET status='done',completed_at=?,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL
        WHERE id=? AND status='blocked'",params![now,root])?!=1{return Err(Error::StatementChangedRows(0));}
    let metadata =
        json!({"kind":"kanban_swarm_v1","goal":goal,"worker_count":created.worker_ids.len()});
    tx.execute("INSERT INTO task_runs(task_id,profile,step_key,status,outcome,summary,metadata,started_at,ended_at)
        SELECT id,assignee,current_step_key,'completed','completed',?,?,?,? FROM tasks WHERE id=?",
        params![SUMMARY,metadata.to_string(),now,now,root])?;
    let run = tx.last_insert_rowid();
    kb::append_event(
        tx,
        root,
        "completed",
        Some(json!({"result_len":0,"summary":SUMMARY})),
        Some(run),
        now,
    )?;
    Ok(run)
}
pub fn create_swarm(
    db: &mut Connection,
    host: &mut dyn SwarmHost,
    goal: &str,
    workers: &[SwarmWorkerSpec],
    verifier_assignee: &str,
    synthesizer_assignee: &str,
    opt: &SwarmOptions<'_>,
) -> Result<SwarmCreated> {
    check_write(db)?;
    let goal = required(goal, "goal")?;
    let verifier = required(verifier_assignee, "verifier_assignee")?;
    let synthesizer = required(synthesizer_assignee, "synthesizer_assignee")?;
    if workers.is_empty() {
        return Err(Error::InvalidParameterName(
            "at least one worker is required".into(),
        ));
    }
    for (i, spec) in workers.iter().enumerate() {
        required(&spec.profile, &format!("workers[{}].profile", i + 1))?;
        required(&spec.title, &format!("workers[{}].title", i + 1))?;
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = create_swarm_uncommitted(&tx, host, goal, workers, verifier, synthesizer, opt)?;
    let (status, assignee): (String, Option<String>) = tx.query_row(
        "SELECT status,assignee FROM tasks WHERE id=?",
        [&created.root_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let run = if status == "blocked" {
        Some(activate_root_inline(
            &tx,
            &created,
            goal,
            now_epoch() as i64,
        )?)
    } else {
        None
    };
    tx.commit()?;
    if let Some(run) = run {
        kb::recompute_ready(db, now_epoch() as i64, None)?;
        host.task_completed(&created.root_id, assignee.as_deref(), run, SUMMARY);
    }
    Ok(created)
}
fn create_swarm_uncommitted(
    tx: &Transaction<'_>,
    host: &mut dyn SwarmHost,
    goal: &str,
    workers: &[SwarmWorkerSpec],
    verifier: &str,
    synthesizer: &str,
    opt: &SwarmOptions<'_>,
) -> Result<SwarmCreated> {
    let mut create = |mut req: Value| {
        req["created_by"] = json!(opt.created_by);
        req["tenant"] = json!(opt.tenant);
        req["workspace_kind"] = json!(opt.workspace_kind);
        req["workspace_path"] = json!(opt.workspace_path);
        host.create_task(tx, &req)
    };
    let title = format!(
        "Swarm: {}",
        goal.lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect::<String>()
    );
    let root = create(json!({
        "title":opt.root_title.filter(|s|!s.is_empty()).unwrap_or(&title),
        "body":format!("Kanban Swarm v1 planning/root card. This card is completed immediately so parallel workers can start while it remains the shared blackboard and audit anchor.\n\nGoal:\n{goal}"),
        "assignee":opt.created_by,"priority":opt.priority,"idempotency_key":opt.idempotency_key,"initial_status":"blocked"
    }))?;
    if let Some(existing) = SwarmCreated::recover(&root, &latest_blackboard(tx, &root)?["topology"])
    {
        return Ok(existing);
    }
    let suffix=format!("\n\n## Swarm protocol\n- Swarm root / shared blackboard: \x60{root}\x60.\n- Read sibling/parent handoffs from Kanban context before working.\n- Put machine-readable facts in completion metadata.\n- Put cross-worker notes on the root task using structured comments.\n- Goal: {goal}\n");
    let mut ids = Vec::new();
    for spec in workers {
        let priority = if spec.priority == 0 {
            opt.priority
        } else {
            spec.priority
        };
        ids.push(create(json!({"title":spec.title,"body":format!("{}{suffix}",spec.body),"assignee":spec.profile,
            "parents":[root],"priority":priority,"skills":(!spec.skills.is_empty()).then_some(&spec.skills),"max_runtime_seconds":spec.max_runtime_seconds}))?);
    }
    let verify = create(
        json!({"title":opt.verifier_title,"assignee":verifier,"parents":ids,"priority":opt.priority,"skills":["requesting-code-review"],
        "body":format!("Review every worker handoff and blackboard update. Gate the swarm: complete only with metadata {{\"gate\": \"pass\"}} when evidence is sufficient; otherwise block with exact missing work.{suffix}")}),
    )?;
    let synth = create(
        json!({"title":opt.synthesizer_title,"assignee":synthesizer,"parents":[verify],"priority":opt.priority,"skills":["humanizer"],
        "body":format!("Synthesize the verified worker outputs into the final deliverable. Do not start until the verifier has passed the gate.{suffix}")}),
    )?;
    let created = SwarmCreated {
        root_id: root,
        worker_ids: ids,
        verifier_id: verify,
        synthesizer_id: synth,
    };
    let mut topology = created.as_dict();
    topology["goal"] = json!(goal);
    let body = comment("topology", &topology)?;
    let author = required(opt.created_by, "author")?;
    let now = now_epoch() as i64;
    tx.execute(
        "INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?,?,?,?)",
        params![created.root_id, author, body, now],
    )?;
    kb::append_event(
        tx,
        &created.root_id,
        "commented",
        Some(json!({"author":author,"len":body.chars().count()})),
        None,
        now,
    )?;
    Ok(created)
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SwarmWorkerSpec {
        profile,
        title,
        body,
        skills => [],
        priority => 0,
        max_runtime_seconds => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SwarmCreated {
        root_id,
        worker_ids,
        verifier_id,
        synthesizer_id,
    }
}

crate::native::inputs::fields! {
    Payload {
        value,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        synthesizer_id,
        verifier_id,
        worker_ids => [],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::OptionalExtension;
    #[derive(Default)]
    struct Host {
        fail: bool,
        hooks: usize,
    }
    impl SwarmHost for Host {
        fn create_task(&mut self, tx: &Transaction<'_>, req: &Value) -> Result<String> {
            if let Some(key) = req["idempotency_key"].as_str() {
                if let Some(id) = tx
                    .query_row("SELECT id FROM tasks WHERE idempotency_key=?", [key], |r| {
                        r.get(0)
                    })
                    .optional()?
                {
                    return Ok(id);
                }
            }
            if self.fail && req["assignee"] == "verify" {
                return Err(Error::InvalidQuery);
            }
            let id = req["assignee"].as_str().unwrap();
            tx.execute("INSERT INTO tasks(id,title,assignee,status,created_at,idempotency_key) VALUES(?1,?2,?1,?3,0,?4)",
                params![id,req["title"].as_str(),req["initial_status"].as_str().unwrap_or("todo"),req["idempotency_key"].as_str()])?;
            if let Some(parents) = req["parents"].as_array() {
                for p in parents {
                    tx.execute(
                        "INSERT INTO task_links(parent_id,child_id) VALUES(?,?)",
                        [p.as_str().unwrap(), id],
                    )?;
                }
            }
            Ok(id.into())
        }
        fn task_completed(&mut self, _: &str, _: Option<&str>, _: i64, _: &str) {
            self.hooks += 1;
        }
    }
    #[test]
    fn graph_is_atomic_and_replayable() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(kb::SCHEMA_SQL)?;
        let mut host = Host {
            fail: true,
            hooks: 0,
        };
        let workers = [
            parse_worker_arg("a:One: x, y,")?,
            parse_worker_arg("b:Two")?,
        ];
        assert_eq!(workers[0].skills, ["x", "y"]);
        let opts = SwarmOptions {
            idempotency_key: Some("once"),
            ..Default::default()
        };
        let create = |db: &mut Connection, host: &mut Host| {
            create_swarm(db, host, "goal", &workers, "verify", "synth", &opts)
        };
        assert!(create(&mut db, &mut host).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM tasks", [], |r| r.get::<_, i64>(0))?,
            0
        );
        host.fail = false;
        let ids = create(&mut db, &mut host)?;
        assert_eq!(create(&mut db, &mut host)?, ids);
        assert_eq!(host.hooks, 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM tasks WHERE status='ready'", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM task_links", [], |r| r
                .get::<_, i64>(0))?,
            5
        );
        post_blackboard_update(&mut db, &ids.root_id, "a", "progress", &json!(1))?;
        post_blackboard_update(&mut db, &ids.root_id, "b", "progress", &json!(2))?;
        let v = latest_blackboard(&db, &ids.root_id)?;
        assert_eq!(v["progress"], 2);
        assert_eq!(v["_authors"]["progress"], "b");
        Ok(())
    }
}
