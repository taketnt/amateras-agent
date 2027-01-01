//! Explicit native-owner pruning. Receipts identify committed rows even when cleanup fails.
use super::{
    session_contract::{AuthorityRefusal, SessionActor},
    session_controls::{denied, fields, invalid, text, ControlResult},
};
use crate::persistence::{
    conversation::sessions::{DeleteManyOptions, SessionRepository},
    core::identity::SessionId,
    gateway::routing::RoutingRepository,
    housekeeping::maintenance::{PruneCriteria, SessionMaintenance, PRUNE_FILTER_NAMES},
};
use serde_json::{json, Value};
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn filters(raw: &Value) -> ControlResult<PruneCriteria> {
    let mut c = PruneCriteria::default();
    for (k, v) in raw.as_object().ok_or_else(invalid)? {
        if (k != "older_than_days" && !PRUNE_FILTER_NAMES.contains(&k.as_str()))
            || v.is_array()
            || v.is_object()
        {
            return Err(invalid());
        }
        if v.is_null() {
            continue;
        }
        let number = || v.as_f64().filter(|n| n.is_finite()).ok_or_else(invalid);
        let integer = || v.as_i64().filter(|n| *n >= 0).ok_or_else(invalid);
        let boolean = || v.as_bool().ok_or_else(invalid);
        let string = || text(v).map(String::from);
        match k.as_str() {
            "older_than_days" => {
                if number()? < 0.0 {
                    return Err(invalid());
                }
            }
            "source" => {
                string()?;
            }
            "last_active_before" => c.last_active_before = Some(number()?),
            "last_active_after" => c.last_active_after = Some(number()?),
            "started_before" => c.started_before = Some(number()?),
            "started_after" => c.started_after = Some(number()?),
            "title_like" => c.title_like = Some(string()?),
            "end_reason" => c.end_reason = Some(string()?),
            "cwd_prefix" => c.cwd_prefix = Some(string()?),
            "min_messages" => c.min_messages = Some(integer()?),
            "max_messages" => c.max_messages = Some(integer()?),
            "model_like" => c.model_like = Some(string()?),
            "provider" => c.provider = Some(string()?),
            "user_id" => c.user_id = Some(string()?),
            "chat_id" => c.chat_id = Some(string()?),
            "chat_type" => c.chat_type = Some(string()?),
            "branch_like" => c.branch_like = Some(string()?),
            "min_tokens" => c.min_tokens = Some(integer()?),
            "max_tokens" => c.max_tokens = Some(integer()?),
            "min_tool_calls" => c.min_tool_calls = Some(integer()?),
            "max_tool_calls" => c.max_tool_calls = Some(integer()?),
            "archived" => c.archived = Some(boolean()?),
            "include_pinned" => c.include_pinned = boolean()?,
            "lineage_tips_only" => c.lineage_tips_only = boolean()?,
            _ => return Err(invalid()),
        }
    }
    Ok(c)
}
pub struct PruneContext<'a, S, R, M> {
    pub actor: &'a SessionActor,
    pub profile_id: &'a str,
    pub native_owner: bool,
    pub admission_open: bool,
    pub sessions: &'a S,
    pub routing: &'a R,
    pub maintenance: &'a mut M,
    pub media_root: &'a str,
}
impl<S: SessionRepository, R: RoutingRepository, M: SessionMaintenance> PruneContext<'_, S, R, M> {
    pub fn prune(
        &mut self,
        p: &Value,
        cleanup: impl FnOnce(&[SessionId], &str, Option<&SessionId>) -> ControlResult<()>,
        retire: impl FnOnce(&[SessionId]),
    ) -> ControlResult {
        if !self.native_owner
            || self.actor.subject.is_empty()
            || !self.actor.capabilities.contains("session:operator")
        {
            return Err(denied());
        }
        if self.actor.profile_id != self.profile_id {
            return Err(AuthorityRefusal::new("profile_mismatch"));
        }
        fields(
            p,
            &["filters", "never_active_days", "ids", "empty", "profile"],
        )?;
        if [
            p.get("filters").is_some(),
            !p["never_active_days"].is_null(),
            !p["ids"].is_null(),
            p["empty"] == true,
        ]
        .into_iter()
        .filter(|v| *v)
        .count()
            != 1
        {
            return Err(invalid());
        }
        if !self.admission_open {
            return Err(AuthorityRefusal::new("runtime_draining"));
        }
        if !p["ids"].is_null() {
            let selected = p["ids"]
                .as_array()
                .filter(|v| v.len() <= 500)
                .ok_or_else(invalid)?;
            let mut ids = vec![];
            for item in selected {
                let sid = SessionId(text(item)?.into());
                if !ids.contains(&sid) {
                    ids.push(sid)
                }
            }
            if ids.is_empty() {
                return Ok(json!({"deleted":0,"skipped_ids":[]}));
            }
            let primary = if ids.len() == 1 {
                ids.first().cloned()
            } else {
                None
            };
            let result = self
                .sessions
                .delete_many(
                    ids,
                    DeleteManyOptions {
                        skip_guarded: true,
                        include_compression_chain: true,
                        media_root: self.media_root.into(),
                    },
                )
                .map_err(|_| storage())?;
            retire(&result.removed_ids);
            cleanup(&result.removed_ids, "delete", primary.as_ref())?;
            return Ok(
                json!({"deleted":result.deleted,"skipped_ids":result.skipped_guarded.into_iter().map(|s|s.0).collect::<Vec<_>>() }),
            );
        }
        if p["empty"] == true {
            let removed = self
                .sessions
                .delete_empty(self.media_root.into())
                .map_err(|_| storage())?;
            retire(&removed);
            cleanup(&removed, "empty_sweep", None)?;
            return Ok(json!({"deleted":removed.len()}));
        }
        if let Some(raw) = p.get("filters") {
            let criteria = filters(raw)?;
            let result = self
                .maintenance
                .prune_sessions(
                    raw["older_than_days"].as_f64(),
                    raw["source"].as_str(),
                    &criteria,
                    true,
                    self.media_root,
                )
                .map_err(|_| storage())?;
            retire(&result.deleted_ids);
            cleanup(&result.deleted_ids, "prune", None)?;
            let mut out = json!({"deleted":result.count});
            if result.incomplete {
                out["incomplete"] = json!(true)
            }
            return Ok(out);
        }
        let days = p["never_active_days"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(invalid)?;
        let result = self
            .routing
            .prune_never_active(days, None, self.media_root)
            .map_err(|_| storage())?;
        retire(&result.deleted_ids);
        if !result.deleted_ids.is_empty() || result.sessions_skipped > 0 {
            let primary = if result.deleted_ids.len() == 1 && result.sessions_skipped == 0 {
                result.deleted_ids.first()
            } else {
                None
            };
            cleanup(&result.removed_ids, "delete", primary)?;
            let ids: Vec<_> = result.deleted_ids.iter().map(|s| s.0.clone()).collect();
            self.routing
                .sweep_routing_entries_for_sessions(&ids)
                .map_err(|_| storage())?;
        }
        Ok(
            json!({"deleted":result.sessions_deleted,"routing_deleted":result.routing_entries_deleted,"skipped":result.sessions_skipped}),
        )
    }
}

crate::native::inputs::fields! {
    Params {
        empty,
        ids,
        never_active_days,
    }
}

crate::native::inputs::required! {
    Params {
        filters,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        filters ["filters"],
    }
}

crate::native::inputs::checks! {
    Params {
        empty_is_true ["empty"] eq => true,
    }
}
