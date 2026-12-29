//! Profile-scoped routing. The caller owns the approved local persistence transaction.
use super::{config_env_refs::Environment, setup_hidden_env::is_setup_hidden_env};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const CORE: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "AUXILIARY_APPROVAL_MODEL",
    "AUXILIARY_APPROVAL_PROVIDER",
    "AUXILIARY_VIDEO_MODEL",
    "AUXILIARY_VISION_MODEL",
    "AUXILIARY_VISION_PROVIDER",
    "AWS_ACCESS_KEY_ID",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_DEFAULT_REGION",
    "AWS_EC2_METADATA_DISABLED",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AZURE_ANTHROPIC_KEY",
    "AZURE_CLIENT_ID",
    "AZURE_CLIENT_SECRET",
    "AZURE_FEDERATED_TOKEN_FILE",
    "AZURE_TENANT_ID",
    "BEDROCK_BASE_URL",
    "CODEX_HOME",
    "CODEX_THREAD_ID",
    "OPENROUTER_BASE_URL",
    "SLACK_IGNORED_CHANNELS",
    "SLACK_SIGNING_SECRET",
    "VERTEX_PROJECT_ID",
    "VERTEX_REGION",
    "A2A_ADVERTISED_TOOLSETS",
    "A2A_AGENT_DESCRIPTION",
    "A2A_ALLOWED_USERS",
    "A2A_MAX_PINGPONG_TURNS",
    "A2A_PROVIDER_ORG",
    "A2A_PROVIDER_URL",
    "A2A_PUBLIC_URL",
    "A2A_RATE_LIMIT",
    "A2A_REPLY_TIMEOUT",
    "A2A_REQUIRE_CARD_SIGNATURE",
    "A2A_TRUSTED_PEERS",
    "A2A_TRUSTED_SIGNERS",
    "GOOGLE_CHAT_BOOTSTRAP_SPACES",
    "GOOGLE_CHAT_DEBUG_RAW",
    "GOOGLE_CHAT_MAX_BYTES",
    "GOOGLE_CHAT_MAX_MESSAGES",
    "GOOGLE_CHAT_SUBSCRIPTION",
    "LINE_BUTTON_LABEL",
    "LINE_DELIVERED_TEXT",
    "LINE_EXPIRED_TEXT",
    "LINE_INTERRUPTED_TEXT",
    "LINE_PENDING_TEXT",
    "OPENROUTER_IMAGE_MODEL",
    "SLACK_ALLOW_BOTS",
    "SLACK_API_HUMAN_USERS",
    "SLACK_DEDUP_TTL_SECONDS",
    "SLACK_DISABLE_DMS",
    "SLACK_IGNORE_OTHER_USER_MENTIONS",
    "SLACK_MENTION_PATTERNS",
    "SLACK_REACTIONS",
    "SLACK_REACTION_TRIGGERS",
    "SLACK_REACTION_TRIGGER_TARGET",
    "SLACK_REQUIRE_MENTION_CHANNELS",
    "SLACK_STRICT_MENTION",
    "SLACK_THREAD_FOLLOWUP_SILENCE",
    "TEAMS_CHANNEL_ID",
    "TEAMS_CHAT_ID",
    "TEAMS_DELIVERY_MODE",
    "TEAMS_SERVICE_URL",
    "TEAMS_TEAM_ID",
    "SLACK_BOT_TOKEN",
    "SLACK_APP_TOKEN",
    "LINE_CHANNEL_SECRET",
    "LINE_CHANNEL_ACCESS_TOKEN",
    "TEAMS_APP_ID",
    "TEAMS_APP_PASSWORD",
    "ANTHROPIC_API_KEY",
    "EXA_API_KEY",
    "OPENROUTER_API_KEY",
    "AMATERAS_MODEL_API_KEY",
    "AMATERAS_DELEGATION_API_KEY",
];

pub fn valid_name(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

#[derive(Default)]
pub struct Routing {
    declared: BTreeSet<String>,
    plugins: BTreeMap<String, BTreeSet<String>>,
}

impl Routing {
    pub fn declare(&mut self, name: &str) {
        if valid_name(name) {
            self.declared.insert(name.to_ascii_uppercase());
        }
    }

    pub fn note_loaded_plugin_env(&mut self, owner: &str, manifest: &Value) {
        let mut names = BTreeSet::new();
        for section in ["requires_env", "optional_env"] {
            for entry in manifest[section].as_array().into_iter().flatten() {
                if let Some(name) = entry
                    .as_str()
                    .or_else(|| entry["name"].as_str())
                    .filter(|s| valid_name(s))
                {
                    names.insert(name.to_ascii_uppercase());
                }
            }
        }
        self.plugins.insert(owner.to_owned(), names);
    }

    pub fn loaded_plugin_env(&self) -> BTreeSet<String> {
        self.plugins.values().flatten().cloned().collect()
    }

    pub fn is_registered_env_name(&self, name: &str) -> bool {
        CORE.contains(&name)
            || self.declared.contains(name)
            || is_setup_hidden_env(name)
            || self.plugins.values().any(|names| names.contains(name))
    }

    pub fn is_env_owned_elsewhere(&self, name: &str, own: Option<&str>) -> bool {
        let name = name.trim().to_ascii_uppercase();
        let base = name
            .rsplit_once('_')
            .filter(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            .map_or(name.as_str(), |(k, _)| k);
        let prefix = format!("{}_", name.split('_').next().unwrap_or(""));
        let matches = |s: &str| {
            s == name || s == base || (is_setup_hidden_env(&name) && s.starts_with(&prefix))
        };
        name.starts_with("AMATERAS_")
            || CORE.iter().any(|s| matches(s))
            || self.declared.iter().any(|s| matches(s))
            || self.plugins.iter().any(|(owner, names)| {
                Some(owner.as_str()) != own && names.iter().any(|s| matches(s))
            })
    }

    pub fn is_env_setting_key(&self, key: &str) -> bool {
        valid_name(key)
            && ((key.as_bytes()[0].is_ascii_uppercase() && key == key.to_ascii_uppercase())
                || self.is_registered_env_name(&key.to_ascii_uppercase()))
    }

    pub fn read_env_setting<'a>(
        &self,
        key: &str,
        env: &'a Environment,
        config: &'a Value,
    ) -> Option<&'a str> {
        if !self.is_env_setting_key(key) {
            return None;
        }
        env.get(&key.to_ascii_uppercase())
            .map(String::as_str)
            .or_else(|| config[key].as_str())
    }

    pub fn edit_setting(
        &self,
        key: &str,
        value: Option<&str>,
        config: &mut Value,
        persist: impl FnOnce(&str, Option<&str>, &Value) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let name = key.to_ascii_uppercase();
        if !self.is_env_setting_key(key) || !self.is_registered_env_name(&name) {
            return Err("unregistered setting".into());
        }
        let mut next = config.clone();
        let fields = next.as_object_mut().ok_or("config must be a mapping")?;
        let stale = fields.remove(key).is_some() | fields.remove(&name).is_some();
        let normalized = value
            .map(|v| super::config_credential_values::normalize_env_value_for_write(&name, v))
            .transpose()?;
        let changed = persist(&name, normalized.as_deref(), &next)?;
        *config = next;
        Ok(changed || stale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn owner_and_rollback() {
        let mut r = Routing::default();
        r.note_loaded_plugin_env("a", &json!({"requires_env":[{"name":"LOCAL_TEST"}]}));
        assert!(r.is_env_owned_elsewhere("local_test_2", None));
        assert!(!r.is_env_owned_elsewhere("local_test", Some("a")));
        assert!(!r.is_env_setting_key("model.api_key"));
        let mut doc = json!({"LOCAL_TEST":"old"});
        assert!(r
            .edit_setting("local_test", None, &mut doc, |_, _, _| Err("denied".into()))
            .is_err());
        assert_eq!(doc["LOCAL_TEST"], "old");
    }
}
