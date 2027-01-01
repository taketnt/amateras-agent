//! Profile-local, non-secret options. A proposal never opens an adapter.
use super::{
    config::{bool_token, messaging, PlatformConfig},
    platform_activation::ActivationEvidence,
    platform_env::{
        env_extras, env_home_channel, env_reply_mode, EnvCred, EnvExtra, Parser, PublicEnv,
    },
    platform_registry::{PlatformRegistry, SUPPORTED},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub fn saved_platform_config(data: &Value, name: &str) -> Option<PlatformConfig> {
    if !messaging(name) {
        return None;
    }
    data["platforms"]
        .get(name)
        .filter(|v| v.is_object())
        .map(PlatformConfig::from_dict)
}
pub fn apply_env_overrides(
    data: &mut Value,
    profile: &str,
    registry: &PlatformRegistry,
    env: &PublicEnv,
    credential_names: &BTreeSet<String>,
) -> Result<(), &'static str> {
    if !data.is_object() || !data["platforms"].is_object() || profile.trim().is_empty() {
        return Err("invalid settings");
    }
    let mut proposal = data.clone();
    if let Some(v) = env
        .get("GATEWAY_MULTIPLEX_PROFILES")
        .and_then(|s| bool_token(s))
    {
        proposal["multiplex_profiles"] = json!(v)
    }
    if let Some(value) = env.get("GATEWAY_ON_ALL_ADAPTERS_DOWN") {
        let mode = value.trim().to_ascii_lowercase();
        if matches!(mode.as_str(), "stay_alive" | "exit") {
            proposal["on_all_adapters_down"] = json!(mode)
        }
    }
    let mut evidence = ActivationEvidence::new(data, &Value::Null, &[], &[]);
    evidence.add_env_names(credential_names.iter().map(String::as_str));
    evidence.add_env_names(
        env.iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(k, _)| k.as_str()),
    );
    for name in SUPPORTED
        .into_iter()
        .filter(|s| messaging(s) && evidence.has_evidence(registry, s))
    {
        let Some(entry) = registry.get(Some(profile), name) else {
            continue;
        };
        let Some(credentials) = EnvCred::bundled(name) else {
            continue;
        };
        let prefix = name.to_ascii_uppercase();
        let was_present = proposal["platforms"].get(name).is_some();
        let enabled = entry.deps_present && credentials.credentials_present(credential_names);
        if !was_present && !enabled {
            continue;
        }
        let row = &mut proposal["platforms"][name];
        if row.is_null() {
            *row = json!({"extra":{}})
        }
        if !row.is_object() {
            return Err("invalid adapter options");
        }
        if row["extra"].is_null() {
            row["extra"] = json!({})
        }
        if !row["extra"].is_object() {
            return Err("invalid adapter extra");
        }
        let explicit = row.get("enabled").is_some();
        for (field, suffix, parse) in [
            (
                "mention_patterns",
                "MENTION_PATTERNS",
                Parser::MentionPatterns,
            ),
            ("bot_users", "BOT_USERS", Parser::Csv),
            ("dm_policy", "DM_POLICY", Parser::Lower),
            ("group_policy", "GROUP_POLICY", Parser::Lower),
            ("allow_bots", "ALLOW_BOTS", Parser::Lower),
            ("allowed_users", "ALLOWED_USERS", Parser::Csv),
            ("allowed_chats", "ALLOWED_CHATS", Parser::Csv),
            ("channel_ids", "CHANNEL_IDS", Parser::Csv),
            ("max_message_length", "MAX_MESSAGE_LENGTH", Parser::Integer),
        ] {
            let variable = format!("{prefix}_{suffix}");
            env_extras(
                &mut row["extra"],
                env,
                &[EnvExtra {
                    field,
                    variable: &variable,
                    parse,
                    strip: true,
                }],
            );
        }
        for (key, suffix) in [
            ("require_mention", "REQUIRE_MENTION"),
            ("thread_replies", "THREAD_REPLIES"),
        ] {
            if let Some(v) = env
                .get(&format!("{prefix}_{suffix}"))
                .and_then(|s| bool_token(s))
            {
                row["extra"][key] = json!(v)
            }
        }
        if !explicit {
            row["enabled"] = json!(enabled);
            if enabled
                && entry
                    .validate_config
                    .is_some_and(|valid| !valid(&PlatformConfig::from_dict(row).settings))
            {
                row["enabled"] = json!(false);
            }
        }
        if let Some(base) = &credentials.home {
            env_home_channel(&mut proposal, name, env, base, credentials.home_strip)
        }
        env_reply_mode(&mut proposal, name, env, &format!("{prefix}_REPLY_TO_MODE"));
    }
    *data = proposal;
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("API_SERVER_CORS_ORIGINS", InputType::Text, None),
        Input::new("API_SERVER_KEY", InputType::Text, None),
        Input::new(
            "GATEWAY_RELAY_ALLOW_DIRECT_PLATFORMS",
            InputType::Text,
            None,
        ),
        Input::new("GATEWAY_RELAY_URL", InputType::Text, None),
        Input::new("MSGRAPH_WEBHOOK_ACCEPTED_RESOURCES", InputType::Text, None),
        Input::new(
            "MSGRAPH_WEBHOOK_ALLOWED_SOURCE_CIDRS",
            InputType::Text,
            None,
        ),
        Input::new("MSGRAPH_WEBHOOK_CLIENT_STATE", InputType::Text, None),
        Input::new("MSGRAPH_WEBHOOK_ENABLED", InputType::Flag, None),
        Input::new("MSGRAPH_WEBHOOK_PORT", InputType::Integer, None),
        Input::new("WEBHOOK_ENABLED", InputType::Flag, None),
    ]
};

crate::hermes_cli::config::readers! {
    YamlCfg {
        gateway,
        platforms,
    }
}

crate::native::inputs::fields! {
    ExistingExtra {
        enabled_explicit ["_enabled_explicit"] => false,
    }
    Extra {
        enabled_explicit ["_enabled_explicit"] => false,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    GatewaySection {
        platforms,
    }
}

crate::native::inputs::required! {
    Chat {
        chat_id,
    }
    Extra {
        relay_url,
    }
    Home {
        chat_id,
        thread_id,
    }
    Nested {
        platforms,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Chat {
        chat_id,
        name => "Home",
        thread_id,
    }
    Home {
        chat_id,
        name || "Home",
        thread_id,
    }
    YamlCfg {
        gateway,
        platforms,
    }
}

crate::native::inputs::edits! {
    Block {
        pop_home_channel remove ["home_channel"] => null,
    }
    Extra {
        pop_enabled_explicit remove ["_enabled_explicit"] => false,
    }
    Seed {
        pop_home_channel remove ["home_channel"] => null,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_key ["key"],
    }
}
