//! Atomic default assignment and dispatch accounting.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;
#[derive(Default, Debug, PartialEq, Eq)]
pub struct DispatchResult {
    pub skipped_unassigned: Vec<String>,
    pub auto_assigned_default: Vec<String>,
}
pub fn apply_default_assignee(
    db: &mut Connection,
    task_id: &str,
    assignee: &str,
    dry_run: bool,
) -> bool {
    if dry_run {
        return true;
    }
    let mut apply = || -> rusqlite::Result<bool> {
        super::kanban_db_connect::check_write(db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "UPDATE tasks SET assignee=? WHERE id=? AND (assignee IS NULL OR assignee='')",
            [assignee, task_id],
        )? != 1
        {
            return Ok(false);
        }
        let payload = json!({"assignee":assignee,"source":"kanban.default_assignee"}).to_string();
        tx.execute("INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?,NULL,'assigned',?,CAST(strftime('%s','now') AS INTEGER))",[task_id,&payload])?;
        tx.commit()?;
        Ok(true)
    };
    apply().unwrap_or(false)
}
pub fn fill_default_assignee<'a>(
    db: &mut Connection,
    task_id: &str,
    default_assignee: Option<&'a str>,
    result: &mut DispatchResult,
    dry_run: bool,
) -> rusqlite::Result<Option<&'a str>> {
    let Some(name) = default_assignee.filter(|s| !s.is_empty()) else {
        result.skipped_unassigned.push(task_id.into());
        return Ok(None);
    };
    if !apply_default_assignee(db, task_id, name, dry_run) {
        let current = db
            .query_row("SELECT assignee FROM tasks WHERE id=?", [task_id], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten();
        if current.as_deref().unwrap_or_default().is_empty() {
            result.skipped_unassigned.push(task_id.into());
        }
        return Ok(None);
    }
    result.auto_assigned_default.push(task_id.into());
    Ok(Some(name))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assignment_and_event_are_atomic() -> rusqlite::Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,assignee TEXT);INSERT INTO tasks VALUES('a',NULL)")?;
        assert!(apply_default_assignee(&mut db, "a", "test", true));
        assert!(!apply_default_assignee(&mut db, "a", "test", false));
        db.execute_batch("CREATE TABLE task_events(task_id,run_id,kind,payload,created_at)")?;
        let mut result = DispatchResult::default();
        assert_eq!(
            fill_default_assignee(&mut db, "a", Some("x"), &mut result, false)?,
            Some("x")
        );
        assert_eq!(
            fill_default_assignee(&mut db, "a", Some("y"), &mut result, false)?,
            None
        );
        assert!(result.skipped_unassigned.is_empty());
        assert_eq!(result.auto_assigned_default, ["a"]);
        Ok(())
    }
}
