//! Plan only on explicit authorization. Never start workers here.
use super::{
    kanban_db::recompute_ready,
    kanban_db_connect::check_write,
    kanban_db_graph::{decompose_triage_task, validate_children_graph},
    kanban_specify::{extract_json_blob, task_prompt_fields, title_body},
};
use crate::cron::jobs_time::now_epoch;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const SYSTEM_PROMPT: &str = r#"You are the Kanban decomposer for the Amateras Agent board.

A user dropped a rough idea into the Triage column. Your job is to break it
into a small graph of concrete child tasks and route each one to the best-
matching profile from the available roster.

You will be given:
  - The original task title and body
  - The list of available profiles (each with name + description)
  - The fallback "default_assignee" used when no profile fits

Output a single JSON object with this exact shape:

  {
    "fanout": true,
    "rationale": "<one sentence on why this decomposition>",
    "tasks": [
      {
        "title": "<concrete task title, imperative voice, <= 80 chars>",
        "body":  "<detailed spec for the worker on this child task>",
        "assignee": "<profile name from the roster, or null for default>",
        "parents": [<int>, ...]
      },
      ...
    ]
  }

Rules:
  - "parents" is a list of INDICES (0-based) into this same "tasks" list,
    expressing actual data dependencies. Tasks with no parents run in
    PARALLEL. Tasks with parents wait until every parent completes.
  - Prefer parallelism. If two tasks can be done independently, give
    them no parents so the dispatcher fans them out at once.
  - Use 2-6 tasks for normal work. Don't create 20 tiny tasks. Don't
    cram everything into 1 task.
  - Pick assignees from the roster by matching the task to the profile's
    DESCRIPTION (not just the name). When nothing matches well, use null
    and the system will route to the default_assignee.
  - Each child task body is what a fresh worker will read with no other
    context — be specific about goal, approach, and acceptance criteria.

When the task is genuinely a single unit of work (no useful decomposition),
return:

  {
    "fanout": false,
    "rationale": "<one sentence>",
    "title": "<tightened title>",
    "body":  "<concrete spec for a single worker>",
    "assignee": "<profile name from the roster, or null for default>"
  }

In that case the task stays as one work item, just with a tightened spec and
a concrete assignee. If no profile fits, use null and the system will route to
the default_assignee.

No preamble, no closing remarks, no code fences. Output only the JSON object.
"#;

#[derive(Clone, Debug, Default)]
pub struct DecomposeOutcome {
    pub task_id: String,
    pub ok: bool,
    pub reason: String,
    pub fanout: bool,
    pub child_ids: Option<Vec<String>>,
    pub new_title: Option<String>,
}
#[derive(Default)]
pub struct Profiles {
    pub active: String,
    pub roster: Vec<(String, String)>,
    /// Explicit existence checks can succeed even when roster discovery fails.
    pub existing: HashSet<String>,
}
pub trait DecomposerHost {
    fn authorized(&self, task_id: &str) -> bool;
    fn config(&self) -> Option<Value>;
    fn profiles(&self) -> Profiles;
    fn call_aux(&mut self, task_id: &str, request: &Value) -> Result<String, &'static str>;
}
#[derive(Debug)]
pub struct Routing {
    pub orchestrator: String,
    pub default_assignee: String,
    pub auto_promote: bool,
    pub roster: Vec<Value>,
    pub valid_names: HashSet<String>,
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub fn load_routing(config: &Value, profiles: &Profiles, root: Option<&str>) -> Routing {
    let cfg = &config["kanban"];
    let valid_names: HashSet<String> = profiles
        .roster
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let resolve = |key: &str| {
        for name in [cfg[key].as_str(), root]
            .into_iter()
            .flatten()
            .map(str::trim)
        {
            if !name.is_empty() && (valid_names.contains(name) || profiles.existing.contains(name))
            {
                return name.to_owned();
            }
        }
        let active = profiles.active.trim();
        if active.is_empty() {
            "default".into()
        } else {
            active.into()
        }
    };
    let roster = profiles
        .roster
        .iter()
        .map(|(name, d)| {
            let desc = d.trim();
            let description = if desc.is_empty() {
                format!("(no description; profile named '{name}')")
            } else {
                desc.to_owned()
            };
            json!({"name":name,"description":description,"has_description":!desc.is_empty()})
        })
        .collect();
    Routing {
        orchestrator: resolve("orchestrator_profile"),
        default_assignee: resolve("default_assignee"),
        auto_promote: cfg.get("auto_promote_children").is_none_or(truthy),
        roster,
        valid_names,
    }
}
pub fn format_roster(roster: &[Value]) -> String {
    if roster.is_empty() {
        return "  (no profiles installed — decomposer cannot route work)".into();
    }
    roster
        .iter()
        .map(|e| {
            format!(
                "  - {}{}: {}",
                e["name"].as_str().unwrap_or_default(),
                if e["has_description"] == true {
                    ""
                } else {
                    " ⚠ undescribed"
                },
                e["description"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn choose(value: &Value, routing: &Routing) -> String {
    let s = value.as_str().unwrap_or_default().trim();
    if !s.is_empty() && routing.valid_names.contains(s) {
        s.into()
    } else {
        routing.default_assignee.clone()
    }
}
pub fn clean_children(raw: &[Value], routing: &Routing) -> Result<Vec<Value>, String> {
    raw.iter()
        .enumerate()
        .map(|(i, entry)| {
            if !entry.is_object() {
                return Err(format!("tasks[{i}] is not an object"));
            }
            let title = entry["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("tasks[{i}].title is missing or empty"))?;
            let parents = entry["parents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .filter_map(|p| usize::try_from(p).ok())
                .filter(|&p| p < raw.len() && p != i)
                .collect::<Vec<_>>();
            Ok(json!({"title":title.chars().take(200).collect::<String>(),
            "body":entry["body"].as_str().unwrap_or_default().trim(),
            "assignee":choose(&entry["assignee"],routing),"parents":parents}))
        })
        .collect()
}

pub fn list_triage_ids(db: &Connection, tenant: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut st=db.prepare("SELECT id FROM tasks WHERE status='triage' AND (?1 IS NULL OR tenant=?1) ORDER BY priority DESC,created_at ASC LIMIT 1000")?;
    let rows = st.query_map([tenant], |r| r.get(0))?;
    rows.collect()
}
fn apply_single(
    db: &mut Connection,
    id: &str,
    title: Option<&str>,
    body: Option<&str>,
    choice: &str,
    author: &str,
) -> rusqlite::Result<bool> {
    check_write(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old=tx.query_row("SELECT coalesce(title,''),coalesce(body,''),coalesce(assignee,'') FROM tasks WHERE id=? AND status='triage'",
        [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
    let Some((old_title, old_body, current)) = old else {
        return Ok(false);
    };
    let mut fields = vec![];
    if title.is_some_and(|s| s != old_title) {
        fields.push("title");
    }
    if body.is_some_and(|s| s != old_body) {
        fields.push("body");
    }
    let assigned = current.is_empty().then(|| choice.trim().to_lowercase());
    if assigned.is_some() {
        fields.push("assignee");
    }
    if tx.execute("UPDATE tasks SET title=COALESCE(?,title),body=COALESCE(?,body),assignee=COALESCE(?,assignee),status='todo' WHERE id=? AND status='triage'",
        params![title,body,assigned,id])?!=1{return Ok(false);}
    let now = now_epoch() as i64;
    if !fields.is_empty() && !author.trim().is_empty() {
        let text = format!(
            "Specified — updated {} and promoted to todo.",
            fields.join(", ")
        );
        tx.execute(
            "INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?,?,?,?)",
            params![id, author.trim(), text, now],
        )?;
    }
    let payload = (!fields.is_empty()).then(|| json!({"changed_fields":fields}).to_string());
    tx.execute(
        "INSERT INTO task_events(task_id,kind,payload,created_at) VALUES(?,'specified',?,?)",
        params![id, payload, now],
    )?;
    tx.commit()?;
    recompute_ready(db, now_epoch() as i64, None)?;
    Ok(true)
}

pub fn decompose_task(
    db: &mut Connection,
    id: &str,
    author: Option<&str>,
    timeout: Option<u64>,
    host: Option<&mut dyn DecomposerHost>,
) -> DecomposeOutcome {
    let fail = |reason: &str| DecomposeOutcome {
        task_id: id.into(),
        reason: reason.into(),
        ..Default::default()
    };
    let task = db
        .query_row(
            "SELECT status,coalesce(title,''),coalesce(body,''),assignee FROM tasks WHERE id=?",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional();
    let (status, title, body, owner) = match task {
        Ok(Some(t)) => t,
        Ok(None) => return fail("unknown task id"),
        Err(_) => return fail("DB error: read failed"),
    };
    if status != "triage" {
        return fail(&format!("task is not in triage (status='{status}')"));
    }
    let Some(host) = host else {
        return fail("auxiliary client unavailable");
    };
    if !db.is_autocommit() || check_write(db).is_err() || !host.authorized(id) {
        return fail("decomposition not authorized");
    }
    let profiles = host.profiles();
    let routing = load_routing(
        &host.config().unwrap_or_default(),
        &profiles,
        owner.as_deref(),
    );
    let f = task_prompt_fields(id, &title, &body);
    let user=format!("Task id: {id}\nTitle: {}\nBody:\n{}\n\nAvailable profiles (assignees you may pick from):\n{}\n\nDefault assignee (used when no profile fits a task): {}\n",
        f["title"].as_str().unwrap_or_default(),f["body"].as_str().unwrap_or_default(),format_roster(&routing.roster),routing.default_assignee);
    let request = json!({"task":"kanban_decomposer","messages":[{"role":"system","content":SYSTEM_PROMPT},{"role":"user","content":user}],
        "temperature":0.3,"max_tokens":4000,"timeout":timeout.filter(|&t|t>0).unwrap_or(180)});
    let raw = match host.call_aux(id, &request) {
        Ok(v) => v,
        Err(kind) => {
            let safe = if !kind.is_empty()
                && kind.len() <= 64
                && kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                kind
            } else {
                "ProviderError"
            };
            return fail(&format!("LLM error: {safe}"));
        }
    };
    let Some(parsed) = extract_json_blob(&raw) else {
        return fail("LLM returned malformed JSON");
    };
    if !host.authorized(id) || check_write(db).is_err() {
        return fail("decomposition not authorized");
    }
    let audit = author
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| (!profiles.active.is_empty()).then_some(profiles.active))
        .or_else(|| std::env::var("USER").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "decomposer".into());
    if !truthy(&parsed["fanout"]) {
        let (title, body) = title_body(&parsed);
        if title.is_none() && body.is_none() {
            return fail("decomposer returned fanout=false with no title/body");
        }
        let choice = choose(&parsed["assignee"], &routing);
        return match apply_single(db, id, title.as_deref(), body.as_deref(), &choice, &audit) {
            Ok(true) => DecomposeOutcome {
                task_id: id.into(),
                ok: true,
                reason: "single task (no fanout)".into(),
                new_title: title,
                ..Default::default()
            },
            Ok(false) => fail("task moved out of triage before promotion"),
            Err(_) => fail("DB error: single-task promotion failed"),
        };
    }
    let Some(raw_tasks) = parsed["tasks"].as_array().filter(|a| !a.is_empty()) else {
        return fail("decomposer returned fanout=true with empty tasks list");
    };
    let children = match clean_children(raw_tasks, &routing) {
        Ok(v) => v,
        Err(reason) => return fail(&reason),
    };
    if let Err(e) = validate_children_graph(&children) {
        return fail(&format!("DB rejected graph: {e}"));
    }
    match decompose_triage_task(
        db,
        id,
        Some(&routing.orchestrator),
        &children,
        Some(&audit),
        routing.auto_promote,
    ) {
        Ok(Some(ids)) => DecomposeOutcome {
            task_id: id.into(),
            ok: true,
            reason: format!("decomposed into {} children", ids.len()),
            fanout: true,
            child_ids: Some(ids),
            new_title: None,
        },
        Ok(None) => fail("task already decomposed or moved out of triage"),
        Err(_) => fail("DB error: decomposition failed"),
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        kanban => {},
    }
    KanbanCfg {
        auto_promote_children => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    DecomposeOutcome {
        task_id,
        ok,
        reason => "",
        fanout => false,
        child_ids => null,
        new_title => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Routing {
        orchestrator,
        default_assignee,
        auto_promote,
        roster,
        valid_names,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        assignee,
        body,
        parents || [],
        title,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        assignee,
        fanout,
        tasks || [],
    }
}

crate::native::inputs::required! {
    Entry {
        description,
        has_description,
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        kanban => {},
    }
    KanbanCfg {
        auto_promote_children => true,
    }
}

crate::native::inputs::checks! {
    Parsed {
        has_fanout ["fanout"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_root_owner_and_clean_graph() {
        let p = Profiles {
            active: "dispatcher".into(),
            roster: vec![("owner".into(), "".into()), ("dev".into(), "build".into())],
            ..Default::default()
        };
        let r = load_routing(
            &json!({"kanban":{"orchestrator_profile":"unknown","auto_promote_children":false}}),
            &p,
            Some("owner"),
        );
        assert_eq!(r.orchestrator, "owner");
        assert!(!r.auto_promote);
        let children = clean_children(
            &[
                json!({"title":" x ","assignee":"nobody","parents":[0,1,-1,7,"a"]}),
                json!({"title":"y","assignee":"dev"}),
            ],
            &r,
        )
        .unwrap();
        assert_eq!(
            children[0],
            json!({"title":"x","body":"","assignee":"owner","parents":[1]})
        );
        assert_eq!(children[1]["assignee"], "dev");
        assert!(clean_children(&[json!({"title":" "})], &r).is_err());
    }
    struct Denied;
    impl DecomposerHost for Denied {
        fn authorized(&self, _: &str) -> bool {
            false
        }
        fn config(&self) -> Option<Value> {
            panic!()
        }
        fn profiles(&self) -> Profiles {
            panic!()
        }
        fn call_aux(&mut self, _: &str, _: &Value) -> Result<String, &'static str> {
            panic!()
        }
    }
    #[test]
    fn deny_before_inference() -> rusqlite::Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE tasks(id,status,title,body,assignee);INSERT INTO tasks VALUES('t','triage','test',NULL,NULL);")?;
        let outcome = decompose_task(&mut db, "t", None, None, Some(&mut Denied));
        assert_eq!(outcome.reason, "decomposition not authorized");
        Ok(())
    }
}
