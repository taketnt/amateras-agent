//! Profile-supplied relay routing configuration. No transport, provisioning or credential lookup.
use crate::gateway::webhook_targets::is_known_platform;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct RelayConfig {
    pub identities: BTreeMap<String, String>,
    pub route_keys: Vec<String>,
    pub display_name: Option<String>,
}
fn list(v: &Value) -> Result<Vec<String>, &'static str> {
    let words: Vec<&str> = match v {
        Value::Null => vec![],
        Value::String(s) => s.split(',').collect(),
        Value::Array(a) => a
            .iter()
            .map(|v| v.as_str().ok_or("invalid relay list"))
            .collect::<Result<_, _>>()?,
        _ => return Err("invalid relay list"),
    };
    if words.iter().any(|s| s.contains(char::is_control)) {
        return Err("invalid relay entry");
    }
    Ok(words
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}
impl RelayConfig {
    pub fn from_config(config: &Value) -> Result<Self, &'static str> {
        let cfg = &config["gateway"];
        if config["platforms"]["relay"]["enabled"] == false || cfg["relay_enabled"] != true {
            return Ok(Self::default());
        }
        let mut identities = BTreeMap::new();
        for platform in list(&cfg["relay_platforms"])? {
            if !is_known_platform(&platform) {
                return Err("unsupported relay platform");
            }
            let bot = cfg["relay_bot_ids"][platform.as_str()]["botId"]
                .as_str()
                .unwrap_or("")
                .trim();
            if bot.contains(char::is_control)
                || identities.insert(platform, bot.to_owned()).is_some()
            {
                return Err("invalid relay identity");
            }
        }
        Ok(Self {
            identities,
            route_keys: list(&cfg["relay_route_keys"])?,
            display_name: cfg["relay_display_name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains(char::is_control))
                .map(|s| s.chars().take(64).collect()),
        })
    }
    pub fn fronts_platform(&self, platform: &str) -> bool {
        is_known_platform(platform) && self.identities.contains_key(platform)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("GATEWAY_RELAY_BOT_IDS", InputType::Text, None),
        Input::new("GATEWAY_RELAY_ID", InputType::Text, None),
        Input::new("GATEWAY_RELAY_PLATFORMS", InputType::Text, None),
        Input::new("GATEWAY_RELAY_ROUTE_KEYS", InputType::Text, None),
        Input::new("GATEWAY_RELAY_SECRET", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        gateway,
        gateway_platforms ["gateway", "platforms"],
        platforms,
        require_mention,
        free_response_channels,
    }
    PlatCfg {
        require_mention,
        free_response_channels,
    }
}

crate::native::failure::named! {
    ProvisionRefused: ["RuntimeError", "Exception"],
}

pub const ORDERED_IDP_KEYS: &[&str] = &["token_url", "client_id", "client_secret", "scope"];
