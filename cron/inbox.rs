//! Route completed agent runs to the Inbox without duplicating transcripts.
use super::{jobs_normalize::truthy, jobs_time::now_epoch};
use serde_json::{json, Value};

pub const INBOX_PLATFORM: &str = "inbox";
pub const INBOX_MARKER: &str = "cron_inbox";
pub const PREVIEW_CHARS: usize = 280;
pub const INBOX_DEFAULT_SOURCES: &[&str] = &["gui"];

pub fn is_inbox_token(part: &str) -> bool {
    part.trim().eq_ignore_ascii_case(INBOX_PLATFORM)
}
pub fn script_job_error(no_agent: bool, delivers: &[Option<&str>]) -> Option<&'static str> {
    (no_agent && delivers.iter().flatten().any(|s|s.split(',').any(is_inbox_token))).then_some(
        "deliver 'inbox' needs an agent run: script-only jobs have no session to file. Use 'local', 'origin' or a platform target instead.")
}
pub fn inbox_target() -> Value {
    json!({"platform":INBOX_PLATFORM,"chat_id":"","thread_id":null})
}

/// This adapter is bound to one profile. A patch returns the actual tip after
/// any compression, which is the row that must be marked unread.
pub trait InboxSessions {
    fn lineage(&self, id: &str) -> Result<Vec<String>, String>;
    fn get_title(&self, id: &str) -> Result<Option<String>, String>;
    fn list_cron_job_runs(&self, job_id: &str, limit: usize) -> Result<Vec<RunSession>, String>;
    fn patch_model_config_at_tip(&self, id: &str, patch: Value) -> Result<String, String>;
    fn set_read(&self, id: &str, read: bool) -> Result<(), String>;
}
pub struct RunSession {
    pub execution_id: Option<String>,
    pub session_id: String,
}

fn run_session(store: &impl InboxSessions, job: &Value) -> Result<Option<String>, String> {
    let Some(exec) = job["execution_id"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let id = job["id"].as_str().ok_or("missing job id")?;
    Ok(store
        .list_cron_job_runs(id, 20)?
        .into_iter()
        .take(20)
        .find(|r| r.execution_id.as_deref() == Some(exec))
        .map(|r| r.session_id)
        .filter(|s| !s.is_empty()))
}
pub fn target_for(
    store: &impl InboxSessions,
    job: &Value,
    creating_chat: impl FnOnce() -> Option<Value>,
) -> Result<Option<Value>, String> {
    if !truthy(&job["execution_id"]) || run_session(store, job)?.is_some() {
        return Ok(Some(inbox_target()));
    }
    Ok(creating_chat())
}
fn in_bot_chat(store: &impl InboxSessions, session_id: &str) -> Result<bool, String> {
    if session_id.is_empty() {
        return Ok(false);
    }
    let lineage = store.lineage(session_id)?;
    for id in std::iter::once(session_id).chain(lineage.iter().map(String::as_str)) {
        if store.get_title(id)?.as_deref() == Some("Bot Chat") {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn default_deliver<'a>(
    store: &impl InboxSessions,
    deliver: Option<&'a str>,
    source: Option<&str>,
    session_id: &str,
) -> Option<&'a str> {
    if matches!(deliver, None | Some("" | "origin"))
        && source.is_some_and(|s| INBOX_DEFAULT_SOURCES.contains(&s))
        && !in_bot_chat(store, session_id).unwrap_or(true)
    {
        Some(INBOX_PLATFORM)
    } else {
        deliver
    }
}
pub fn file_run(
    store: &impl InboxSessions,
    job: &Value,
    content: &str,
) -> Result<Option<String>, String> {
    let Some(session) = run_session(store, job)? else {
        return Ok(Some("inbox: this run has no session to file".into()));
    };
    let preview: String = content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(PREVIEW_CHARS)
        .collect();
    let name = if truthy(&job["name"]) {
        &job["name"]
    } else {
        &job["id"]
    };
    let tip = store.patch_model_config_at_tip(
        &session,
        json!({(INBOX_MARKER):{
            "job_id":job["id"],"job_name":name,"delivered_at":now_epoch(),"preview":preview
        }}),
    )?;
    store.set_read(&tip, false)?;
    Ok(None)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        execution_id,
        id,
        name,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        name_or_id ["name", "id"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_execution_id ["execution_id"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Sessions;
    impl InboxSessions for Sessions {
        fn lineage(&self, _: &str) -> Result<Vec<String>, String> {
            Ok(vec!["root".into()])
        }
        fn get_title(&self, id: &str) -> Result<Option<String>, String> {
            Ok((id == "root").then(|| "Bot Chat".into()))
        }
        fn list_cron_job_runs(&self, _: &str, limit: usize) -> Result<Vec<RunSession>, String> {
            assert_eq!(limit, 20);
            Ok(vec![RunSession {
                execution_id: Some("e".into()),
                session_id: "run".into(),
            }])
        }
        fn patch_model_config_at_tip(&self, id: &str, patch: Value) -> Result<String, String> {
            assert_eq!(id, "run");
            assert_eq!(patch[INBOX_MARKER]["preview"], "a b");
            Ok("tip".into())
        }
        fn set_read(&self, id: &str, read: bool) -> Result<(), String> {
            assert_eq!(id, "tip");
            assert!(!read);
            Ok(())
        }
    }
    #[test]
    fn bot_chat_default_and_matching_execution() {
        assert!(script_job_error(true, &[Some("local, Inbox")]).is_some());
        assert_eq!(
            default_deliver(&Sessions, Some("origin"), Some("gui"), "child"),
            Some("origin")
        );
        assert_eq!(
            default_deliver(&Sessions, None, Some("gui"), ""),
            Some("inbox")
        );
        let job = json!({"id":"job","execution_id":"e"});
        assert_eq!(file_run(&Sessions, &job, " a\n b ").unwrap(), None);
        assert_eq!(
            target_for(
                &Sessions,
                &json!({"id":"job","execution_id":"other"}),
                || Some(json!("chat"))
            )
            .unwrap(),
            Some(json!("chat"))
        );
    }
}
