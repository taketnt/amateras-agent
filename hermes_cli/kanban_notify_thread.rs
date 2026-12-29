use crate::gateway::session_context::SessionContext;
use rusqlite::{Connection, Result};

pub struct NotifyTarget<'a> {
    pub task_id: &'a str,
    pub platform: &'a str,
    pub chat_id: &'a str,
    pub thread_id: Option<&'a str>,
}
fn session_thread_for(ctx: &SessionContext, target: &NotifyTarget<'_>) -> Option<String> {
    if ctx
        .bound_session_env("AMATERAS_SESSION_PLATFORM")
        .eq_ignore_ascii_case(target.platform)
        && ctx.bound_session_env("AMATERAS_SESSION_CHAT_ID") == target.chat_id
    {
        let id = ctx.bound_session_env("AMATERAS_SESSION_THREAD_ID");
        return (!id.is_empty()).then(|| id.to_owned());
    }
    None
}
fn chat_threads(db: &Connection, target: &NotifyTarget<'_>) -> Result<Vec<Option<String>>> {
    let mut stmt = db.prepare(
        "SELECT NULLIF(CAST(thread_id AS TEXT),'') FROM kanban_notify_subs
        WHERE task_id=?1 AND platform=?2 COLLATE NOCASE AND CAST(chat_id AS TEXT)=?3",
    )?;
    let rows = stmt.query_map([target.task_id, target.platform, target.chat_id], |row| {
        row.get(0)
    })?;
    rows.collect()
}
pub fn resolve_unsubscribe_thread(
    db: &Connection,
    ctx: &SessionContext,
    target: &NotifyTarget<'_>,
) -> Result<Option<String>> {
    if let Some(t) = target.thread_id {
        return Ok(Some(t.into()));
    }
    let mut threads = chat_threads(db, target)?;
    if threads.iter().any(Option::is_none) {
        return Ok(None);
    }
    let current = session_thread_for(ctx, target);
    if threads.contains(&current) {
        return Ok(current);
    }
    if threads.len() == 1 {
        return Ok(threads.pop().flatten());
    }
    Ok(None)
}
pub fn resolve_subscribe_thread(
    db: &Connection,
    ctx: &SessionContext,
    target: &NotifyTarget<'_>,
    mut notice: impl FnMut(&str),
) -> Result<Option<String>> {
    if let Some(t) = target.thread_id {
        return Ok(Some(t.into()));
    }
    if let Some(t) = session_thread_for(ctx, target) {
        notice(&format!(
            "(no --thread-id given, using this session's thread_id={t})"
        ));
        return Ok(Some(t));
    }
    let mut ids: Vec<_> = chat_threads(db, target)?.into_iter().flatten().collect();
    ids.sort();
    if let Some(t) = ids.first() {
        let alternatives = if ids.len() > 1 {
            format!(
                " (others: {}, pass --thread-id to choose)",
                ids[1..].join(", ")
            )
        } else {
            String::new()
        };
        notice(&format!("(no --thread-id given, inherited thread_id={t} from this task's existing {}:{} subscription{alternatives})",target.platform,target.chat_id));
    }
    Ok(ids.into_iter().next())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn root_priority_and_ambiguous_threads() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE kanban_notify_subs(task_id TEXT,platform TEXT,chat_id TEXT,thread_id TEXT);
            INSERT INTO kanban_notify_subs VALUES('x','slack','room','b'),('x','Slack','room','a'),('z','slack','room','0');")?;
        let t = NotifyTarget {
            task_id: "x",
            platform: "slack",
            chat_id: "room",
            thread_id: None,
        };
        let mut ctx = SessionContext::default();
        assert_eq!(
            resolve_subscribe_thread(&db, &ctx, &t, |_| {})?.as_deref(),
            Some("a")
        );
        assert_eq!(resolve_unsubscribe_thread(&db, &ctx, &t)?, None);
        ctx.set_session_vars(&json!({"platform":"slack","chat_id":"room","thread_id":"b"}));
        assert_eq!(
            resolve_unsubscribe_thread(&db, &ctx, &t)?.as_deref(),
            Some("b")
        );
        db.execute_batch("INSERT INTO kanban_notify_subs VALUES('x','slack','room','');")?;
        assert_eq!(resolve_unsubscribe_thread(&db, &ctx, &t)?, None);
        assert_eq!(
            resolve_subscribe_thread(&db, &ctx, &t, |_| {})?.as_deref(),
            Some("b")
        );
        Ok(())
    }
}
