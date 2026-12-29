//! Static anthropic provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "anthropic",
        "api_mode": "anthropic_messages",
        "base_url": "https://api.anthropic.com",
        "auth_type": "api_key",
        "env_vars": [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN"
        ],
        "supports_model_listing": true,
        "aliases": [
            "claude",
            "claude-oauth",
            "claude-code"
        ],
        "default_aux_model": "claude-haiku-4-5-20251001"
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}

use serde_json::Value;
use std::collections::BTreeSet;
pub const MAX_MODEL_PAGES: usize = 20;
#[derive(Default)]
pub struct ModelListing {
    models: Vec<String>,
    seen: BTreeSet<String>,
    cursors: BTreeSet<String>,
    next: Option<String>,
    pages: usize,
}
impl ModelListing {
    /// Consume a supplied page only if it belongs to the expected cursor.
    pub fn push(
        &mut self,
        after_id: Option<&str>,
        page: &Value,
    ) -> Result<Option<&str>, &'static str> {
        if self.pages >= MAX_MODEL_PAGES
            || (self.pages > 0 && self.next.is_none())
            || self.next.as_deref() != after_id
        {
            return Err("unexpected model page");
        }
        let rows = page["data"].as_array().ok_or("invalid model list")?;
        for id in rows
            .iter()
            .filter_map(|v| v["id"].as_str())
            .filter(|s| !s.is_empty())
        {
            if self.seen.insert(id.to_string()) {
                self.models.push(id.to_string())
            }
        }
        self.pages += 1;
        self.next = if page["has_more"] == true && self.pages < MAX_MODEL_PAGES {
            page["last_id"]
                .as_str()
                .filter(|s| !s.is_empty() && self.cursors.insert((*s).into()))
                .map(String::from)
        } else {
            None
        };
        Ok(self.next.as_deref())
    }
    pub fn models(&self) -> &[String] {
        &self.models
    }
}
