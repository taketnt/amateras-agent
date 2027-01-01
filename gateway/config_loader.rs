//! Layer host-decoded YAML and legacy JSON without mutating process environment.
use super::{
    config::{gateway_bool, messaging, GatewayConfig},
    config_env::apply_env_overrides,
    platform_env::PublicEnv,
    platform_registry::{PlatformRegistry, SUPPORTED},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};
const EXTRA: &[&str] = &[
    "unauthorized_dm_behavior",
    "notice_delivery",
    "reply_prefix",
    "reply_in_thread",
    "cron_continuable_surface",
    "require_mention",
    "send_read_receipts",
    "free_response_channels",
    "mention_patterns",
    "voice_mention_patterns",
    "exclusive_bot_mentions",
    "dm_policy",
    "allow_from",
    "allow_admin_from",
    "user_allowed_commands",
    "group_policy",
    "group_allow_from",
    "group_allow_admin_from",
    "group_user_allowed_commands",
    "channel_skill_bindings",
    "channel_prompts",
    "allow_silence",
    "allowed_users",
    "allowed_chats",
    "group_allowed_chats",
    "allow_bots",
    "port",
    "thread_replies",
    "channel_ids",
    "max_message_length",
    "bot_users",
];
pub fn public_extra(source: &Value) -> Value {
    let mut extra = json!({});
    for key in EXTRA {
        if let Some(v) = source["extra"].get(*key).or_else(|| source.get(*key)) {
            extra[*key] = v.clone()
        }
    }
    extra
}
pub fn load_legacy_gateway_json(home: &Path) -> Result<Value, &'static str> {
    let path = home.join("gateway.json");
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        other => other.map_err(|_| "gateway config unavailable")?,
    };
    if !home.is_absolute() || !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err("invalid gateway config file");
    }
    let data = std::fs::read(path).map_err(|_| "gateway config unavailable")?;
    serde_json::from_slice::<Value>(&data)
        .ok()
        .filter(Value::is_object)
        .ok_or("invalid gateway JSON")
}
fn merge_layer(row: &mut Value, layer: &Value) -> Result<(), &'static str> {
    if !layer.is_object() || (!layer["extra"].is_null() && !layer["extra"].is_object()) {
        return Err("invalid platform settings");
    }
    if let Some(enabled) = layer.get("enabled") {
        row["enabled"] = json!(gateway_bool(enabled, false))
    }
    for key in [
        "home_channel",
        "reply_to_mode",
        "gateway_restart_notification",
        "typing_indicator",
        "typing_status_text",
        "channel_overrides",
    ] {
        if let Some(value) = layer.get(key) {
            row[key] = value.clone()
        }
    }
    if let Some(extra) = public_extra(layer).as_object() {
        for (key, value) in extra {
            row["extra"][key.as_str()] = value.clone()
        }
    }
    Ok(())
}
pub fn merge_platform_sections(legacy: &Value, raw: &Value) -> Result<Value, &'static str> {
    let mut platforms = json!({});
    let gateway = &raw["gateway"];
    let blocks = [
        &legacy["platforms"],
        &gateway["platforms"],
        &raw["platforms"],
        gateway,
        raw,
    ];
    if blocks.iter().any(|v| !v.is_null() && !v.is_object()) {
        return Err("invalid gateway section");
    }
    for name in SUPPORTED.into_iter().filter(|name| messaging(name)) {
        let mut row = json!({"extra":{}});
        let mut present = false;
        for block in blocks {
            if let Some(layer) = block.get(name) {
                merge_layer(&mut row, layer)?;
                present = true;
            }
        }
        if present {
            platforms[name] = row;
        }
    }
    Ok(platforms)
}
pub fn bridge_toplevel_keys(legacy: &Value, raw: &Value) -> Result<Value, &'static str> {
    if !legacy.is_object() || !raw.is_object() {
        return Err("gateway configuration must be an object");
    }
    let mut data = json!({});
    let gateway = &raw["gateway"];
    for key in [
        "stt",
        "stt_enabled",
        "stt_echo_transcripts",
        "group_sessions_per_user",
        "thread_sessions_per_user",
        "multiplex_profiles",
        "profile_routes",
        "max_concurrent_sessions",
        "systemd_watchdog_seconds",
        "streaming",
        "reset_triggers",
        "always_log_local",
        "write_sessions_json",
        "loop_watchdog",
        "loop_watchdog_probe_interval_s",
        "loop_watchdog_probe_timeout_s",
        "loop_watchdog_max_strikes",
        "filter_silence_narration",
        "session_store_max_age_days",
        "unauthorized_dm_behavior",
        "unauthorized_dm_decline_message",
        "on_all_adapters_down",
        "sessions_dir",
    ] {
        let top = raw.get(key);
        let nested = gateway.get(key);
        let old = legacy.get(key);
        let value = match key {
            "systemd_watchdog_seconds" => nested.or(old),
            "multiplex_profiles" => top.or(old).or(nested),
            "streaming" => top.filter(|v| v.is_object()).or(nested).or(old),
            "profile_routes" => top.filter(|v| !v.is_null()).or(nested).or(old),
            _ => top.or(nested).or(old),
        };
        if let Some(v) = value {
            data[key] = v.clone()
        }
    }
    data["platforms"] = merge_platform_sections(legacy, raw)?;
    Ok(data)
}
pub fn load_gateway_config_file(
    home: &Path,
    profile: &str,
    registry: &PlatformRegistry,
    env: &PublicEnv,
    credential_names: &BTreeSet<String>,
    read_yaml: impl FnOnce(&Path) -> Result<Value, &'static str>,
) -> Result<GatewayConfig, &'static str> {
    if !home.is_absolute() || profile.trim().is_empty() {
        return Err("missing gateway profile");
    }
    let legacy = load_legacy_gateway_json(home)?;
    let raw = read_yaml(&home.join("config.yaml"))?;
    let mut data = bridge_toplevel_keys(&legacy, &raw)?;
    apply_env_overrides(&mut data, profile, registry, env, credential_names)?;
    GatewayConfig::from_dict(home, &data)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("GATEWAY_ALLOW_ALL_USERS", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    YamlCfg {
        platforms,
        gateway,
        allow_all_users,
        require_mention,
        telegram,
        signal => {},
    }
    PlatformCfg {
        extra => {},
        channel_overrides,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct UnregisteredPlatform {
        value: String,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        extra,
    }
    Data {
        gateway,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        extra,
    }
    GatewaySection {
        allow_all_users,
        platforms,
    }
    PlatBlock {
        extra => {},
    }
    YamlCfg {
        telegram || {},
    }
}

crate::native::inputs::required! {
    Block {
        extra,
    }
    PlatformCfg {
        channel_overrides,
        enabled,
    }
    SignalCfg {
        require_mention,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    PlatBlock {
        enabled ["enabled"],
    }
    PlatformCfg {
        channel_overrides ["channel_overrides"],
        enabled ["enabled"],
    }
    SignalCfg {
        require_mention ["require_mention"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Managed {
        gateway,
    }
    Nested {
        extra,
    }
    NestedGateway {
        platforms,
    }
    Plat {
        extra,
    }
    PlatformCfg {
        channel_overrides,
        extra => {},
    }
    Root {
        extra,
    }
    YamlCfg {
        allow_all_users,
        gateway,
        platforms,
        require_mention,
        signal => {},
    }
}

crate::native::inputs::edits! {
    SigPlat {
        setdefault_extra insert ["extra"] => {},
    }
    TgPlat {
        setdefault_extra insert ["extra"] => {},
    }
}

crate::native::inputs::assign! {
    Effective {
        set_extra ["extra"],
    }
    Extra {
        set_enabled_explicit ["_enabled_explicit"] => true,
    }
    Managed {
        set_platforms ["platforms"],
    }
    Merged {
        set_extra ["extra"],
    }
    MergedExtra {
        set_enabled_explicit ["_enabled_explicit"] => true,
    }
    PlatData {
        set_channel_overrides ["channel_overrides"],
        set_enabled ["enabled"],
    }
}
