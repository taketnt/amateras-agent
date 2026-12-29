//! Explicit local refinement. A host prepares media and accepts a single review job.
use super::session_controls::{denied, AuthorityConnection, ControlResult};
use crate::persistence::{
    core::errors::AuthorityRefusal,
    sqlite::{
        authority::_local,
        conversation::_store::{
            lineage_tail::lineage_rows,
            sql_common::{in_one_read, resume_lineage_ids},
        },
    },
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

#[derive(Default, Clone)]
pub struct Reviews(Arc<Mutex<HashSet<(String, String)>>>);
pub struct Review {
    registry: Reviews,
    profile: String,
    session: String,
    target: String,
    pub task_id: String,
    pub focus: Option<String>,
    pub history: Vec<Value>,
    pub media: Vec<Value>,
    pub allow_skill_management: bool,
}
impl Drop for Review {
    fn drop(&mut self) {
        self.registry
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(self.profile.clone(), self.session.clone()));
    }
}
impl Review {
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn publish(
        &self,
        message: &str,
        current: impl FnOnce(&str, &str, &str) -> bool,
        publish: impl FnOnce(&str, &str, &Value),
    ) -> bool {
        if message.is_empty() || !current(&self.profile, &self.session, &self.target) {
            return false;
        }
        publish(&self.session, "review.summary", &json!({"text":message}));
        true
    }
}
#[allow(clippy::too_many_arguments)]
pub fn refine_local_session(
    reviews: &Reviews,
    db: &Connection,
    c: &AuthorityConnection,
    sid: &str,
    focus: &str,
    focus_text: Option<&str>,
    media: &[Value],
    nonce: &str,
    allowed_tools: &[String],
    prepare_media: impl FnOnce(&str, &[Value]) -> ControlResult<Vec<Value>>,
    accept: impl FnOnce(Review) -> ControlResult<()>,
    on_start: impl FnOnce(),
) -> ControlResult {
    let params = json!({"session_id":sid});
    c.session(&params, "session:control")?;
    let storage = |_: rusqlite::Error| AuthorityRefusal::new("storage_unavailable");
    let (target, history) = in_one_read(db, |db| {
        let receipt = _local::receipt(db, sid).map_err(|_| rusqlite::Error::InvalidQuery)?;
        if receipt.profile_id != c.profile()
            || receipt.principal_id != c.subject()
            || receipt
                .policy
                .get("source")
                .and_then(Value::as_str)
                .is_none_or(|s| !matches!(s, "cli" | "gui" | "tui" | "acp" | "oneshot" | "tool"))
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let target = receipt.current_target().0;
        let lineage = resume_lineage_ids(db, &target)?;
        let history = lineage_rows(db, &lineage, false)?
            .rows
            .into_iter()
            .map(|m| {
                let mut out = json!({});
                for key in ["role", "content", "name", "tool_calls", "tool_call_id"] {
                    if !m[key].is_null() {
                        out[key] = m[key].clone();
                    }
                }
                out
            })
            .collect::<Vec<_>>();
        Ok((target, history))
    })
    .map_err(storage)?;
    if history.is_empty() {
        return Ok(json!({"status":"empty"}));
    }
    if nonce.len() < 6 || !nonce.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(denied());
    }
    let key = (c.profile().to_owned(), sid.to_owned());
    if !reviews
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key)
    {
        return Ok(json!({"status":"already_running"}));
    }
    let task_id = format!("refine_{}", &nonce[..6]);
    let mut review = Review {
        registry: reviews.clone(),
        profile: c.profile().into(),
        session: sid.into(),
        target,
        task_id: task_id.clone(),
        history,
        focus: Some(focus_text.unwrap_or(focus))
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        media: vec![],
        allow_skill_management: allowed_tools.iter().any(|s| s == "skill_manage"),
    };
    if !media.is_empty() {
        review.media = prepare_media(&review.target, media)?;
        if review.media.len() != media.len() {
            return Err(AuthorityRefusal::new("invalid_params"));
        }
    }
    accept(review)?;
    on_start();
    Ok(json!({"status":"started","task_id":task_id}))
}
