use crate::persistence::{
    conversation::sessions::{parse_model_config, SessionRepository},
    core::identity::SessionId,
};
use serde_json::Value;
use std::collections::HashMap;
pub const SESSION_EPOCH_KEY: &str = "prompt_refresh_epoch";
#[derive(Default)]
pub struct PromptRefresh {
    pub seen: Option<i64>,
    pub cached: Option<String>,
}
impl PromptRefresh {
    pub fn stored_prompt_refresh_epoch(&mut self, requested: i64, row: &Value) -> i64 {
        let applied = parse_model_config(&row["model_config"])
            .get(SESSION_EPOCH_KEY)
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if requested > 0 && applied < requested {
            return requested;
        }
        self.seen = Some(requested);
        0
    }
    pub fn refresh_if_seeded<R: SessionRepository>(
        &self,
        store: &R,
        session: SessionId,
        seeded: bool,
    ) -> Result<Option<i64>, R::Error> {
        seeded
            .then(|| store.request_prompt_refresh(Some(session)))
            .transpose()
    }
    /// Persist the rebuilt prompt first. A failed epoch write leaves the refresh pending.
    pub fn refresh_warm_prompt<R: SessionRepository>(
        &mut self,
        store: &R,
        session: SessionId,
        has_history: bool,
        belongs_here: impl FnOnce(&str) -> bool,
        rebuild: impl FnOnce() -> String,
    ) -> Result<bool, R::Error> {
        let (Some(seen), Some(cached)) = (self.seen, self.cached.as_deref()) else {
            return Ok(false);
        };
        if !has_history {
            return Ok(false);
        }
        if !belongs_here(cached) {
            self.cached = None;
            return Ok(false);
        }
        let epoch = store.prompt_refresh_epoch(session.clone())?;
        if epoch <= seen {
            return Ok(false);
        }
        let prompt = rebuild();
        store.update_system_prompt(session.clone(), Some(prompt.clone()))?;
        self.cached = Some(prompt);
        store.patch_model_config(
            session,
            HashMap::from([(SESSION_EPOCH_KEY.into(), Some(epoch.into()))]),
        )?;
        self.seen = Some(epoch);
        Ok(true)
    }
}
