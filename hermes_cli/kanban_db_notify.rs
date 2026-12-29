//! Subscriptions are purely local. Claims commit before the caller attempts delivery.
use super::{
    kanban_constants::NOTIFY_DELIVERY_MODES, kanban_db::Event, kanban_db_connect::write_txn,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Result};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    pub task_id: &'a str,
    pub platform: &'a str,
    pub chat_id: &'a str,
    pub thread_id: &'a str,
}
impl<'a> Key<'a> {
    pub fn new(
        task_id: &'a str,
        platform: &'a str,
        chat_id: &'a str,
        thread_id: Option<&'a str>,
    ) -> Self {
        Self {
            task_id,
            platform,
            chat_id,
            thread_id: thread_id.unwrap_or_default(),
        }
    }
    fn args(self) -> [&'a str; 4] {
        [self.task_id, self.platform, self.chat_id, self.thread_id]
    }
}
const KEY: &str = " WHERE task_id=?1 AND platform=?2 AND chat_id=?3 AND thread_id=?4";
#[derive(Default)]
pub struct Delivery<'a> {
    pub user_id: Option<&'a str>,
    pub user_id_alt: Option<&'a str>,
    pub chat_type: Option<&'a str>,
    pub notifier_profile: Option<&'a str>,
    pub delivery_mode: Option<&'a str>,
    pub delivery_metadata: Value,
}
fn clean(s: Option<String>) -> Value {
    let mut m = s
        .and_then(|v| serde_json::from_str::<Value>(&v).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    m.retain(|_, v| v.is_boolean() || v.is_string() || v.is_number());
    Value::Object(m)
}
pub fn add_notify_sub(db: &mut Connection, k: Key<'_>, d: &Delivery<'_>, now: i64) -> Result<()> {
    write_txn(db, false, |db| {
        let old: Option<String> = db
            .query_row(
                &format!("SELECT delivery_metadata FROM kanban_notify_subs{KEY}"),
                k.args(),
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let mut m = clean(old);
        if let Some(extra) = d.delivery_metadata.as_object() {
            for (name, v) in extra {
                m[name] = v.clone()
            }
        }
        let chat = d.chat_type.filter(|v| !v.is_empty());
        if let Some(t) = chat {
            m["chat_type"] = json!(t)
        }
        let m = clean(Some(m.to_string()));
        let metadata = m
            .as_object()
            .filter(|v| !v.is_empty())
            .map(|_| m.to_string());
        let mode = d
            .delivery_mode
            .filter(|s| NOTIFY_DELIVERY_MODES.contains(s));
        let initial = mode.unwrap_or(if k.platform == "api_server" {
            "notify+wake"
        } else {
            "notify"
        });
        db.execute("INSERT INTO kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at,last_event_id)
 VALUES(?1,?2,?3,?4,?5,?6,COALESCE(?7,'dm'),?8,?9,?10,?11,COALESCE((SELECT MAX(id) FROM task_events WHERE task_id=?1),0))
 ON CONFLICT(task_id,platform,chat_id,thread_id) DO UPDATE SET
 user_id=COALESCE(NULLIF(user_id,''),NULLIF(?5,''),user_id),
 user_id_alt=COALESCE(NULLIF(user_id_alt,''),NULLIF(?6,''),user_id_alt),
 chat_type=COALESCE(?7,chat_type),notifier_profile=COALESCE(NULLIF(notifier_profile,''),NULLIF(?8,''),notifier_profile),
 delivery_mode=COALESCE(?12,delivery_mode),delivery_metadata=COALESCE(?10,delivery_metadata)",
 params![k.task_id,k.platform,k.chat_id,k.thread_id,d.user_id,d.user_id_alt,chat,d.notifier_profile,initial,metadata,now,mode])?;
        Ok(())
    })
}
#[derive(Default)]
pub struct Filter<'a> {
    pub profiles: Option<&'a [String]>,
    pub include_unowned: bool,
    pub platform: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
}
fn query(f: &Filter<'_>, task: Option<&str>, fields: &str) -> (String, Vec<String>) {
    let mut clauses = vec![];
    let mut args = vec![];
    if let Some(profiles) = f.profiles {
        let owners = profiles
            .iter()
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .collect::<BTreeSet<_>>();
        let mut choices = vec![];
        if !owners.is_empty() {
            choices.push(format!(
                "notifier_profile IN ({})",
                vec!["?"; owners.len()].join(",")
            ));
            args.extend(owners.into_iter().map(String::from))
        }
        if f.include_unowned {
            choices.push("COALESCE(notifier_profile,'')=''".into())
        }
        clauses.push(if choices.is_empty() {
            "0".into()
        } else {
            format!("({})", choices.join(" OR "))
        });
    }
    for (sql, v) in [
        ("task_id=?", task),
        ("LOWER(platform)=LOWER(?)", f.platform),
        ("chat_id=?", f.chat_id),
        ("thread_id=?", f.thread_id),
    ] {
        if let Some(v) = v {
            clauses.push(sql.to_string());
            args.push(v.to_owned())
        }
    }
    let mut sql = format!("SELECT {fields} FROM kanban_notify_subs");
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "))
    }
    (sql, args)
}
pub fn list_notify_subs(
    db: &Connection,
    task: Option<&str>,
    filter: &Filter<'_>,
) -> Result<Vec<Value>> {
    let (sql, args) = query(filter, task, "*");
    let mut stmt = db.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        let mut obj = json!({});
        for k in r.as_ref().column_names() {
            obj[k] = match k {
                "delivery_metadata" => clean(r.get(k)?),
                "created_at" | "last_event_id" | "last_ping_event_id" => {
                    json!(r.get::<_, Option<i64>>(k)?)
                }
                _ => json!(r.get::<_, Option<String>>(k)?),
            };
        }
        Ok(obj)
    })?;
    rows.collect()
}
pub fn count_notify_subs(path: &Path, filter: &Filter<'_>) -> Result<i64> {
    if !path
        .try_exists()
        .map_err(|_| rusqlite::Error::InvalidPath(path.into()))?
    {
        return Ok(0);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='kanban_notify_subs')",[],|r|r.get::<_,bool>(0))?{return Ok(0)}
    let (sql, args) = query(filter, None, "count(*)");
    db.query_row(&sql, rusqlite::params_from_iter(args), |r| r.get(0))
}
pub fn remove_notify_sub(db: &mut Connection, k: Key<'_>) -> Result<bool> {
    write_txn(db, false, |db| {
        Ok(db.execute(&format!("DELETE FROM kanban_notify_subs{KEY}"), k.args())? > 0)
    })
}
pub fn retarget_notify_subs(
    db: &mut Connection,
    platform: &str,
    from: &[String],
    to: &str,
) -> Result<usize> {
    let ids = from
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty() && *s != to)
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        return Ok(0);
    }
    write_txn(db, false, |db| {
        let mut n = 0;
        for id in ids {
            n+=db.execute("UPDATE OR IGNORE kanban_notify_subs SET chat_id=? WHERE LOWER(platform)=LOWER(?) AND chat_id=?",[to,platform,id])?;
            db.execute(
                "DELETE FROM kanban_notify_subs WHERE LOWER(platform)=LOWER(?) AND chat_id=?",
                [platform, id],
            )?;
        }
        Ok(n)
    })
}
pub fn purge_stale_done_notify_subs(db: &mut Connection, days: i64, now: i64) -> Result<usize> {
    if days <= 0 {
        return Ok(0);
    }
    let cutoff = now.saturating_sub(days.saturating_mul(86400));
    write_txn(db, false, |db| {
        db.execute("DELETE FROM kanban_notify_subs WHERE task_id IN (SELECT id FROM tasks t WHERE status IN ('done','blocked') AND COALESCE((SELECT MAX(e.created_at) FROM task_events e WHERE e.task_id=t.id),completed_at,created_at,0)<?)",[cutoff])
    })
}
fn cursor(db: &Connection, k: Key<'_>) -> Result<Option<i64>> {
    db.query_row(
        &format!("SELECT last_event_id FROM kanban_notify_subs{KEY}"),
        k.args(),
        |r| r.get(0),
    )
    .optional()
}
pub fn unseen_events_for_sub(
    db: &Connection,
    k: Key<'_>,
    kinds: &[&str],
) -> Result<(i64, Vec<Event>)> {
    let Some(old) = cursor(db, k)? else {
        return Ok((0, vec![]));
    };
    let mut stmt = db.prepare("SELECT * FROM task_events WHERE task_id=? AND id>? ORDER BY id")?;
    let mut found = vec![];
    for row in stmt.query_map(params![k.task_id, old], Event::from_row)? {
        let e = row?;
        if kinds.is_empty() || kinds.contains(&e.kind.as_str()) {
            found.push(e)
        }
    }
    Ok((found.last().map_or(old, |e| e.id), found))
}
fn cas(db: &Connection, k: Key<'_>, next: i64, expected: i64) -> Result<bool> {
    Ok(db.execute(
        &format!("UPDATE kanban_notify_subs SET last_event_id=?5{KEY} AND last_event_id=?6"),
        params![
            k.task_id,
            k.platform,
            k.chat_id,
            k.thread_id,
            next,
            expected
        ],
    )? == 1)
}
pub fn claim_unseen_events_for_sub(
    db: &mut Connection,
    k: Key<'_>,
    kinds: &[&str],
) -> Result<(i64, i64, Vec<Event>)> {
    write_txn(db, false, |db| {
        let Some(old) = cursor(db, k)? else {
            return Ok((0, 0, vec![]));
        };
        let (next, events) = unseen_events_for_sub(db, k, kinds)?;
        if next != old && !cas(db, k, next, old)? {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok((old, next, events))
    })
}
pub fn advance_notify_cursor(db: &mut Connection, k: Key<'_>, next: i64) -> Result<()> {
    write_txn(db, false, |db| {
        db.execute(
            &format!("UPDATE kanban_notify_subs SET last_event_id=?5{KEY}"),
            params![k.task_id, k.platform, k.chat_id, k.thread_id, next],
        )?;
        Ok(())
    })
}
pub fn record_notify_ping(db: &mut Connection, k: Key<'_>, id: i64) -> Result<()> {
    write_txn(db, false, |db| {
        db.execute(
            &format!(
                "UPDATE kanban_notify_subs SET last_ping_event_id=MAX(last_ping_event_id,?5){KEY}"
            ),
            params![k.task_id, k.platform, k.chat_id, k.thread_id, id],
        )?;
        Ok(())
    })
}
pub fn rewind_notify_cursor(
    db: &mut Connection,
    k: Key<'_>,
    claimed: i64,
    old: i64,
) -> Result<bool> {
    write_txn(db, false, |db| cas(db, k, old, claimed))
}
#[cfg(test)]
mod tests {
    use super::super::{kanban_db::append_event, kanban_db_connect::init_db};
    use super::*;
    #[test]
    fn cursor_does_not_steal_newer_claim() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init_db(&mut db)?;
        let k = Key::new("a", "api_server", "chat", None);
        append_event(&db, "a", "past", None, None, 1)?;
        let d = Delivery {
            user_id: Some("alice"),
            notifier_profile: Some("primary"),
            delivery_metadata: json!({"kind":"local","not_scalar":[]}),
            ..Default::default()
        };
        add_notify_sub(&mut db, k, &d, 1)?;
        append_event(&db, "a", "done", None, None, 2)?;
        add_notify_sub(
            &mut db,
            k,
            &Delivery {
                user_id: Some("bob"),
                ..Default::default()
            },
            2,
        )?;
        let rows = list_notify_subs(&db, None, &Filter::default())?;
        assert_eq!(rows[0]["user_id"], "alice");
        assert_eq!(rows[0]["delivery_mode"], "notify+wake");
        assert_eq!(rows[0]["delivery_metadata"], json!({"kind":"local"}));
        let (old, new, items) = claim_unseen_events_for_sub(&mut db, k, &["done"])?;
        assert_eq!((old, new, items.len()), (1, 2, 1));
        assert!(claim_unseen_events_for_sub(&mut db, k, &[])?.2.is_empty());
        assert!(rewind_notify_cursor(&mut db, k, new, old)?);
        advance_notify_cursor(&mut db, k, 3)?;
        assert!(!rewind_notify_cursor(&mut db, k, new, old)?);
        record_notify_ping(&mut db, k, 3)?;
        record_notify_ping(&mut db, k, 1)?;
        assert_eq!(
            list_notify_subs(&db, None, &Filter::default())?[0]["last_ping_event_id"],
            3
        );
        Ok(())
    }
    #[test]
    fn owner_filter_and_conflicting_retarget() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init_db(&mut db)?;
        for chat in ["a", "b"] {
            add_notify_sub(
                &mut db,
                Key::new("t", "slack", chat, None),
                &Delivery::default(),
                1,
            )?;
        }
        let mut f = Filter {
            profiles: Some(&[]),
            ..Default::default()
        };
        assert!(list_notify_subs(&db, None, &f)?.is_empty());
        f.include_unowned = true;
        assert_eq!(list_notify_subs(&db, None, &f)?.len(), 2);
        assert_eq!(
            retarget_notify_subs(&mut db, "SLACK", &["a".into()], "b")?,
            0
        );
        assert_eq!(list_notify_subs(&db, None, &f)?.len(), 1);
        db.execute(
            "INSERT INTO tasks(id,title,status,created_at) VALUES ('t','card','blocked',1)",
            [],
        )?;
        assert_eq!(purge_stale_done_notify_subs(&mut db, 1, 99999)?, 1);
        Ok(())
    }
}
