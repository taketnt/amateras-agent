//! Dependency validation and atomic triage decomposition.
use super::{kanban_db::recompute_ready, kanban_db_connect::check_write};
use crate::cron::jobs_time::now_epoch;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
fn err(e: rusqlite::Error) -> String {
    e.to_string()
}
pub fn inherit_creator_origin(
    tx: &Transaction<'_>,
    id: &str,
    creator: Option<&str>,
    created_at: i64,
) -> rusqlite::Result<()> {
    let Some(parent) = creator.filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    check_write(tx)?;
    tx.execute("UPDATE tasks SET session_id=COALESCE(session_id,(SELECT session_id FROM tasks WHERE id=?)) WHERE id=?",[parent,id])?;
    tx.execute("INSERT OR IGNORE INTO kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,
        chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at,last_event_id)
        SELECT ?1,platform,chat_id,thread_id,user_id,user_id_alt,COALESCE(chat_type,'dm'),notifier_profile,
        COALESCE(delivery_mode,'notify'),delivery_metadata,?2,(SELECT COALESCE(MAX(id),0) FROM task_events WHERE task_id=?1)
        FROM kanban_notify_subs WHERE task_id=?3",params![id,created_at,parent])?;
    Ok(())
}
pub fn initial_task_state(
    db: &Connection,
    parents: &[String],
    initial_status: &str,
    triage: bool,
    tenant: Option<&str>,
) -> Result<(&'static str, Option<String>), String> {
    let mut tenant = tenant.map(String::from);
    let mut open = false;
    if !parents.is_empty() {
        let mut stmt = db
            .prepare("SELECT status,tenant FROM tasks WHERE id=?")
            .map_err(err)?;
        let mut missing = Vec::new();
        for id in parents {
            let row = stmt
                .query_row([id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .optional()
                .map_err(err)?;
            if let Some((status, scope)) = row {
                if tenant.is_none() {
                    tenant = scope.filter(|s| !s.is_empty());
                }
                open |= status != "done";
            } else {
                missing.push(id.as_str());
            }
        }
        if !missing.is_empty() {
            return Err(format!("unknown parent task(s): {}", missing.join(", ")));
        }
    }
    let status = if initial_status == "blocked" {
        "blocked"
    } else if triage {
        "triage"
    } else if open {
        "todo"
    } else {
        "ready"
    };
    Ok((status, tenant))
}
pub fn validate_children_graph(children: &[Value]) -> Result<Vec<Vec<usize>>, String> {
    let mut parents = vec![Vec::new(); children.len()];
    let mut outgoing = vec![Vec::new(); children.len()];
    for (i, child) in children.iter().enumerate() {
        if !child.is_object() {
            return Err(format!("child[{i}] is not an object"));
        }
        if child["title"].as_str().unwrap_or("").trim().is_empty() {
            return Err(format!("child[{i}].title is required"));
        }
        if child["parents"].is_null() {
            continue;
        }
        let list = child["parents"]
            .as_array()
            .ok_or_else(|| format!("child[{i}].parents must be a list"))?;
        for value in list {
            let p = value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&p| p < children.len())
                .ok_or_else(|| {
                    format!("child[{i}].parents[{value}] is not a valid index into children")
                })?;
            if p == i {
                return Err(format!("child[{i}] cannot list itself as a parent"));
            }
            parents[i].push(p);
            outgoing[p].push(i);
        }
    }
    let mut degree: Vec<_> = parents.iter().map(Vec::len).collect();
    let mut stack: Vec<_> = (0..degree.len()).filter(|&i| degree[i] == 0).collect();
    let mut seen = 0;
    while let Some(i) = stack.pop() {
        seen += 1;
        for &j in &outgoing[i] {
            degree[j] -= 1;
            if degree[j] == 0 {
                stack.push(j);
            }
        }
    }
    if seen != children.len() {
        return Err("cyclic dependency detected in decomposed children list".into());
    }
    Ok(parents)
}
fn canonical(name: Option<&str>) -> Result<Option<String>, String> {
    name.map(|n| {
        if n.trim().is_empty() {
            Err("profile name cannot be empty".into())
        } else {
            Ok(n.trim().to_lowercase())
        }
    })
    .transpose()
}
struct Root {
    tenant: Option<String>,
    kind: Option<String>,
    path: Option<String>,
}
fn event(
    tx: &Transaction<'_>,
    id: &str,
    kind: &str,
    payload: Value,
    now: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO task_events(task_id,kind,payload,created_at) VALUES(?,?,?,?)",
        params![id, kind, payload.to_string(), now],
    )?;
    Ok(())
}
fn link(tx: &Transaction<'_>, parent: &str, child: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO task_links(parent_id,child_id) VALUES(?,?)",
        [parent, child],
    )?;
    Ok(())
}
fn insert_decomposed_child(
    tx: &Transaction<'_>,
    id: &str,
    root: &Root,
    child: &Value,
    author: &str,
    now: i64,
) -> Result<String, String> {
    let inherited = root
        .kind
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("scratch");
    let kind = child["workspace_kind"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(inherited);
    let path = child["workspace_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if kind != "worktree" && kind == inherited {
                root.path.as_deref()
            } else {
                None
            }
        });
    let name = match &child["assignee"] {
        Value::Null => None,
        Value::String(s) => canonical(Some(s))?,
        _ => return Err("profile name must be a string".into()),
    };
    let new_id: String = tx
        .query_row("SELECT 't_'||lower(hex(randomblob(4)))", [], |r| r.get(0))
        .map_err(err)?;
    let title = child["title"].as_str().ok_or("missing title")?.trim();
    tx.execute("INSERT INTO tasks(id,title,body,assignee,status,workspace_kind,workspace_path,tenant,created_at,created_by)
        VALUES(?,?,?,?,'todo',?,?,?,?,?)",params![new_id,title,child["body"].as_str(),name,kind,path,root.tenant,now,author]).map_err(err)?;
    event(
        tx,
        &new_id,
        "created",
        json!({"by":author,"from_decompose_of":id}),
        now,
    )
    .map_err(err)?;
    inherit_creator_origin(tx, &new_id, Some(id), now).map_err(err)?;
    Ok(new_id)
}
pub fn decompose_triage_task(
    db: &mut Connection,
    id: &str,
    root_assignee: Option<&str>,
    children: &[Value],
    author: Option<&str>,
    auto_promote: bool,
) -> Result<Option<Vec<String>>, String> {
    if children.is_empty() {
        return Ok(None);
    }
    let owner = canonical(root_assignee)?;
    let parents = validate_children_graph(children)?;
    check_write(db).map_err(err)?;
    let now = now_epoch() as i64;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let root = tx
        .query_row(
            "SELECT tenant,workspace_kind,workspace_path FROM tasks WHERE id=?1 AND status='triage'
        AND NOT EXISTS(SELECT 1 FROM task_events WHERE task_id=?1 AND kind='decomposed')",
            [id],
            |r| {
                Ok(Root {
                    tenant: r.get(0)?,
                    kind: r.get(1)?,
                    path: r.get(2)?,
                })
            },
        )
        .optional()
        .map_err(err)?;
    let Some(root) = root else { return Ok(None) };
    let by = author.filter(|a| !a.is_empty()).unwrap_or("decomposer");
    let ids = children
        .iter()
        .map(|c| insert_decomposed_child(&tx, id, &root, c, by, now))
        .collect::<Result<Vec<_>, _>>()?;
    for (i, list) in parents.iter().enumerate() {
        for &p in list {
            link(&tx, &ids[p], &ids[i]).map_err(err)?;
            event(
                &tx,
                &ids[i],
                "linked",
                json!({"parent":ids[p],"child":ids[i]}),
                now,
            )
            .map_err(err)?;
        }
    }
    for child in &ids {
        link(&tx, child, id).map_err(err)?;
    }
    tx.execute(
        "UPDATE tasks SET status='todo',assignee=COALESCE(?,assignee) WHERE id=?",
        params![owner, id],
    )
    .map_err(err)?;
    if let Some(name) = author.map(str::trim).filter(|a| !a.is_empty()) {
        let text = format!(
            "Decomposed into {}. Root will wake when all children complete.",
            ids.join(", ")
        );
        tx.execute(
            "INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?,?,?,?)",
            params![id, name, text, now],
        )
        .map_err(err)?;
    }
    event(
        &tx,
        id,
        "decomposed",
        json!({"child_ids":ids,"root_assignee":owner}),
        now,
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    if auto_promote {
        recompute_ready(db, now_epoch() as i64, None).map_err(err)?;
    }
    Ok(Some(ids))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycles_and_forward_edges() {
        let a = json!({"title":"a","parents":[1]});
        let b = json!({"title":"b","parents":[0]});
        assert!(validate_children_graph(&[a.clone(), b]).is_err());
        assert_eq!(
            validate_children_graph(&[a, json!({"title":"b"})]).unwrap(),
            vec![vec![1], vec![]]
        );
        assert!(validate_children_graph(&[json!({"title":"a","parents":[0]})]).is_err());
    }
    #[test]
    fn graph_rollback_and_idempotence() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,title,body,assignee,status,workspace_kind,workspace_path,tenant,created_at,created_by,session_id);
            CREATE TABLE task_links(parent_id,child_id);
            CREATE TABLE task_events(id INTEGER PRIMARY KEY,task_id,kind,payload,created_at);
            CREATE TABLE kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at,last_event_id);
            INSERT INTO tasks(id,status,workspace_kind,workspace_path,tenant,session_id) VALUES('root','triage','worktree','/root','p','s');").unwrap();
        let split = |db: &mut Connection, v: Value| {
            decompose_triage_task(db, "root", None, &[json!({"title":"a"}), v], None, false)
        };
        assert!(split(&mut db, json!({"title":"b","assignee":1})).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM tasks", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        let ids = split(&mut db, json!({"title":"b","parents":[0]}))
            .unwrap()
            .unwrap();
        assert_eq!(
            initial_task_state(&db, &ids, "", false, None).unwrap(),
            ("todo", Some("p".into()))
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM tasks WHERE workspace_path IS NULL AND session_id='s'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        db.execute("UPDATE tasks SET status='triage' WHERE id='root'", [])
            .unwrap();
        assert!(split(&mut db, json!({"title":"b"})).unwrap().is_none());
    }
}
