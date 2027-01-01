//! Typed gateway options. Credentials are kept outside the adapter configuration.
use super::{
    platform_adapter::{platform_settings, PlatformSettings},
    platform_registry::SUPPORTED,
    profile_routing::{parse_profile_routes, resolve_route, ProfileRoute, RouteSource},
    run_adapters::AdapterLifecycle,
    run_adapters_recovery::AdapterKey,
    session_identity::RoutingIdentity,
    shutdown_watchdog::{
        ProbeConfig, DEFAULT_LOOP_WATCHDOG_INTERVAL_S, DEFAULT_LOOP_WATCHDOG_MAX_STRIKES,
        DEFAULT_LOOP_WATCHDOG_TIMEOUT_S,
    },
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
pub fn messaging(s: &str) -> bool {
    s != "api_server" && SUPPORTED.contains(&s)
}
pub fn bool_token(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "on" | "y" => Some(true),
        "no" | "false" | "0" | "off" | "n" => Some(false),
        _ => None,
    }
}
pub fn gateway_bool(v: &Value, default: bool) -> bool {
    v.as_bool()
        .or_else(|| v.as_str().and_then(bool_token))
        .or_else(|| v.as_i64().map(|n| n != 0))
        .unwrap_or(default)
}
fn integer(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}
fn number(v: &Value, default: f64, lo: f64, hi: f64) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|s| s.is_finite() && (lo..=hi).contains(s))
        .unwrap_or(default)
}
fn choice(v: &Value, options: &[&str], default: &str) -> String {
    let raw = v.as_str().unwrap_or("").trim().to_ascii_lowercase();
    if options.contains(&raw.as_str()) {
        raw
    } else {
        default.into()
    }
}
pub fn coerce_systemd_watchdog_seconds(v: &Value) -> u32 {
    if v.as_str()
        .is_some_and(|s| !s.trim().bytes().all(|b| b.is_ascii_digit()))
    {
        return 0;
    }
    integer(v)
        .filter(|s| (1..=SYSTEMD_WATCHDOG_MAX_SECONDS).contains(s))
        .unwrap_or(0) as u32
}
pub struct StreamingConfig {
    pub enabled: bool,
    pub transport: String,
    pub edit_interval: f64,
    pub buffer_threshold: usize,
    pub cursor: String,
    pub fresh_final_after_seconds: f64,
}
impl StreamingConfig {
    pub fn from_dict(v: &Value) -> Self {
        let normalize = |raw: &Value| match raw {
            Value::Bool(false) => "off".into(),
            Value::String(s) if !s.trim().is_empty() => s.trim().to_ascii_lowercase(),
            _ => "auto".into(),
        };
        let mode = &v["mode"];
        let transport = if v["transport"].is_null() {
            normalize(mode)
        } else {
            normalize(&v["transport"])
        };
        let enabled = if v.get("enabled").is_some() {
            gateway_bool(&v["enabled"], false)
        } else {
            !mode.is_null() && normalize(mode) != "off"
        };
        Self {
            enabled,
            transport,
            edit_interval: number(
                &v["edit_interval"],
                DEFAULT_STREAMING_EDIT_INTERVAL,
                0.0,
                f64::MAX,
            ),
            buffer_threshold: integer(&v["buffer_threshold"])
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(DEFAULT_STREAMING_BUFFER_THRESHOLD),
            cursor: v["cursor"].as_str().unwrap_or(" ▉").into(),
            fresh_final_after_seconds: number(&v["fresh_final_after_seconds"], 0.0, 0.0, f64::MAX),
        }
    }
    pub fn globally_enabled(&self) -> bool {
        self.enabled && self.transport != "off"
    }
    pub fn enabled_for(&self, local: Option<bool>) -> bool {
        self.globally_enabled() && local.unwrap_or(true)
    }
}
impl ChannelOverride {
    pub fn from_dict(entry: &Value) -> Self {
        let text = |key: &str| entry[key].as_str().map(str::to_owned);
        Self {
            model: text("model"),
            provider: text("provider"),
            system_prompt: text("system_prompt"),
            allow_silence: entry["allow_silence"]
                .as_bool()
                .or_else(|| entry["allow_silence"].as_str().and_then(bool_token)),
            idle_compact_after_seconds: integer(&entry["idle_compact_after_seconds"])
                .map(|v| v.max(0)),
        }
    }
    pub fn to_dict(&self) -> Value {
        let mut out = json!({"model":self.model,"provider":self.provider,"system_prompt":self.system_prompt,"allow_silence":self.allow_silence,"idle_compact_after_seconds":self.idle_compact_after_seconds});
        if let Some(fields) = out.as_object_mut() {
            fields.retain(|_, v| !v.is_null())
        }
        out
    }
}

impl Platform {
    pub fn token_env_name(self) -> Option<&'static str> {
        match self {
            Self::Telegram => Some("TELEGRAM_BOT_TOKEN"),
            Self::Discord => Some("DISCORD_BOT_TOKEN"),
            Self::Slack => Some("SLACK_BOT_TOKEN"),
            Self::Mattermost => Some("MATTERMOST_TOKEN"),
            Self::Matrix => Some("MATRIX_ACCESS_TOKEN"),
            _ => None,
        }
    }
}
pub struct PlatformConfig {
    pub settings: PlatformSettings,
    pub gateway_restart_notification: bool,
    pub extra: Value,
    pub channel_overrides: Value,
}
impl PlatformConfig {
    pub fn from_dict(row: &Value) -> Self {
        let mut input = row
            .as_object()
            .cloned()
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        input["enabled"] = json!(gateway_bool(&row["enabled"], false));
        input["typing_indicator"] = json!(gateway_bool(&row["typing_indicator"], true));
        input["reply_to_mode"] = json!(choice(
            &row["reply_to_mode"],
            &["off", "first", "all"],
            "first"
        ));
        let mut overrides = json!({});
        if let Some(entries) = row["channel_overrides"].as_object() {
            for (name, entry) in entries.iter().filter(|(_, v)| v.is_object()) {
                let mut item = ChannelOverride::from_dict(entry).to_dict();
                // Keep the original spelling in the profile snapshot.
                if let Some(raw) = entry["allow_silence"].as_str() {
                    item["allow_silence"] = json!(raw)
                }
                overrides[name.as_str()] = item;
            }
        }
        Self {
            settings: platform_settings(&input),
            gateway_restart_notification: gateway_bool(&row["gateway_restart_notification"], true),
            extra: super::config_loader::public_extra(row),
            channel_overrides: overrides,
        }
    }
}
pub struct GatewayConfig {
    pub platforms: BTreeMap<String, PlatformConfig>,
    pub profile_routes: Vec<ProfileRoute>,
    pub streaming: StreamingConfig,
    pub multiplex_profiles: Option<bool>,
    pub sessions_dir: PathBuf,
    pub max_concurrent_sessions: Option<usize>,
    pub reset_triggers: Vec<String>,
    pub write_sessions_json: bool,
    pub always_log_local: bool,
    pub filter_silence_narration: bool,
    pub stt_enabled: bool,
    pub stt_echo_transcripts: bool,
    pub group_sessions_per_user: bool,
    pub thread_sessions_per_user: bool,
    pub session_store_max_age_days: u64,
    pub unauthorized_dm_behavior: String,
    pub unauthorized_dm_decline_message: String,
    pub systemd_watchdog_seconds: u32,
    pub loop_watchdog: Option<ProbeConfig>,
    pub on_all_adapters_down: String,
}
impl GatewayConfig {
    pub fn from_dict(home: &Path, d: &Value) -> Result<Self, &'static str> {
        if !home.is_absolute() || !d.is_object() {
            return Err("invalid profile configuration");
        }
        let pick = |key: &str| d.get(key).unwrap_or(&d["gateway"][key]);
        let mut platforms = BTreeMap::new();
        for (name, row) in d["platforms"].as_object().into_iter().flatten() {
            if messaging(name) && row.is_object() {
                platforms.insert(name.clone(), PlatformConfig::from_dict(row));
            }
        }
        let multiplex = pick("multiplex_profiles");
        let section = &d["stt"];
        let watchdog = gateway_bool(pick("loop_watchdog"), true).then(|| ProbeConfig {
            interval: Duration::from_secs_f64(number(
                pick("loop_watchdog_probe_interval_s"),
                DEFAULT_LOOP_WATCHDOG_INTERVAL_S as f64,
                1.0,
                3600.0,
            )),
            timeout: Duration::from_secs_f64(number(
                pick("loop_watchdog_probe_timeout_s"),
                DEFAULT_LOOP_WATCHDOG_TIMEOUT_S as f64,
                1.0,
                600.0,
            )),
            strikes: integer(pick("loop_watchdog_max_strikes"))
                .filter(|n| (1..=1000).contains(n))
                .map_or(DEFAULT_LOOP_WATCHDOG_MAX_STRIKES, |n| n as u32),
        });
        let sessions_dir = home.join(d["sessions_dir"].as_str().unwrap_or("sessions"));
        if !sessions_dir.starts_with(home)
            || sessions_dir
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("sessions outside profile");
        }
        Ok(Self {
            platforms,
            sessions_dir,
            profile_routes: parse_profile_routes(pick("profile_routes")),
            streaming: StreamingConfig::from_dict(pick("streaming")),
            multiplex_profiles: (!multiplex.is_null()).then(|| gateway_bool(multiplex, true)),
            max_concurrent_sessions: integer(pick("max_concurrent_sessions"))
                .filter(|n| *n > 0)
                .and_then(|n| usize::try_from(n).ok()),
            reset_triggers: d["reset_triggers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_else(|| vec!["/new".into(), "/reset".into()]),
            write_sessions_json: gateway_bool(&d["write_sessions_json"], true),
            always_log_local: gateway_bool(&d["always_log_local"], true),
            filter_silence_narration: gateway_bool(&d["filter_silence_narration"], true),
            stt_enabled: gateway_bool(d.get("stt_enabled").unwrap_or(&section["enabled"]), true),
            stt_echo_transcripts: gateway_bool(
                d.get("stt_echo_transcripts")
                    .unwrap_or(&section["echo_transcripts"]),
                true,
            ),
            group_sessions_per_user: gateway_bool(&d["group_sessions_per_user"], true),
            thread_sessions_per_user: gateway_bool(&d["thread_sessions_per_user"], false),
            session_store_max_age_days: integer(&d["session_store_max_age_days"])
                .unwrap_or(90)
                .max(0) as u64,
            unauthorized_dm_behavior: choice(
                &d["unauthorized_dm_behavior"],
                &["pair", "ignore", "decline"],
                "pair",
            ),
            unauthorized_dm_decline_message: d["unauthorized_dm_decline_message"]
                .as_str()
                .unwrap_or("")
                .trim()
                .into(),
            systemd_watchdog_seconds: coerce_systemd_watchdog_seconds(pick(
                "systemd_watchdog_seconds",
            )),
            loop_watchdog: watchdog,
            on_all_adapters_down: choice(
                pick("on_all_adapters_down"),
                &["exit", "stay_alive"],
                "exit",
            ),
        })
    }
    pub fn get_connected_platforms(
        &self,
        profile: &str,
        adapters: &AdapterLifecycle,
    ) -> Vec<String> {
        self.platforms
            .iter()
            .filter(|(n, p)| {
                p.settings.enabled
                    && AdapterKey::new(profile, n).is_ok_and(|k| adapters.is_live(&k))
            })
            .map(|(n, _)| n.clone())
            .collect()
    }
    pub fn get_unauthorized_dm_behavior(&self, name: &str) -> String {
        self.platforms
            .get(name)
            .map(|p| {
                choice(
                    &p.extra["unauthorized_dm_behavior"],
                    &["pair", "ignore", "decline"],
                    &self.unauthorized_dm_behavior,
                )
            })
            .unwrap_or_else(|| self.unauthorized_dm_behavior.clone())
    }
    pub fn route(
        &self,
        source: &RouteSource<'_>,
        primary: &str,
        lookup: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<RoutingIdentity, &'static str> {
        resolve_route(
            &self.profile_routes,
            source,
            primary,
            self.multiplex_profiles.unwrap_or(false),
            lookup,
        )
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("GATEWAY_MULTIPLEX_PROFILES", InputType::Text, None),
        Input::new("GATEWAY_ON_ALL_ADAPTERS_DOWN", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ChannelOverride {
        model: Option<String> => null,
        provider: Option<String> => null,
        system_prompt: Option<String> => null,
        allow_silence: Option<bool> => null,
        idle_compact_after_seconds: Option<i64> => null,
    }
}

crate::native::records::labels! {
    pub enum Platform {
        Local => "local",
        Telegram => "telegram",
        Discord => "discord",
        Whatsapp => "whatsapp",
        WhatsappCloud => "whatsapp_cloud",
        Slack => "slack",
        Signal => "signal",
        Mattermost => "mattermost",
        Matrix => "matrix",
        Email => "email",
        Sms => "sms",
        ApiServer => "api_server",
        Webhook => "webhook",
        MsgraphWebhook => "msgraph_webhook",
        Bluebubbles => "bluebubbles",
        Relay => "relay",
    }
}

pub fn matches_port_binding_platform_values(value: &str) -> bool {
    matches!(
        value,
        "webhook"
            | "api_server"
            | "msgraph_webhook"
            | "bluebubbles"
            | "sms"
            | "whatsapp_cloud"
            | "line"
            | "teams"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        buffer_threshold,
        channel_overrides || {},
        edit_interval,
        enabled,
        extra => {},
        fresh_final_after_seconds,
        gateway,
        home_channel,
        mode,
        multiplex_profiles,
        profile_routes || [],
        quick_commands => {},
        reply_to_mode,
        room_link_url,
        session_store_max_age_days => 90,
        streaming => {},
        stt,
        transport,
    }
}

pub const SYSTEMD_WATCHDOG_MAX_SECONDS: i64 = 2_147_483_647;
pub const DEFAULT_STREAMING_EDIT_INTERVAL: f64 = 0.8;
pub const DEFAULT_STREAMING_BUFFER_THRESHOLD: usize = 24;

crate::native::inputs::required! {
    Data {
        chat_id,
        platform,
        sessions_dir,
    }
    Values {
        idle_compact_after_seconds,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        enabled ["enabled"],
        sessions_dir ["sessions_dir"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    NestedGateway {
        multiplex_profiles,
    }
}

crate::native::inputs::edits! {
    PlatformConfig {
        setdefault_enabled insert ["enabled"] => true,
    }
}

crate::native::inputs::assign! {
    PlatformConfig {
        set_home_channel ["home_channel"],
    }
    Result {
        set_channel_overrides ["channel_overrides"],
        set_home_channel ["home_channel"],
    }
    Values {
        set_idle_compact_after_seconds ["idle_compact_after_seconds"],
    }
}
