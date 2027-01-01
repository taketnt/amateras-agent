//! Read profile configuration snapshots supplied by the host.
use super::{
    platform_env::PublicEnv, response_filters::silence_allowed,
    restart::parse_timeout_keeping_zero, session_identity::RoutingIdentity,
    session_state::SessionState,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
pub const DEFAULT_HUMAN_DELAY_RANGE_MS: (u64, u64) = (800, 2500);
fn token(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim()
}
fn unsigned(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| token(v).parse().ok())
}
pub fn streaming_config_for_source(
    primary: &Value,
    profiles: &BTreeMap<String, Value>,
    id: &RoutingIdentity,
) -> Value {
    let cfg = if id.multiplexed {
        profiles.get(&id.runtime_profile).unwrap_or(primary)
    } else {
        primary
    };
    cfg.get("streaming")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}
pub fn load_prefill_messages(home: &Path, cfg: &Value, env: &PublicEnv) -> Vec<Value> {
    let path = [
        env.get("AMATERAS_PREFILL_MESSAGES_FILE")
            .map(String::as_str)
            .unwrap_or(""),
        token(&cfg["prefill_messages_file"]),
        token(&cfg["agent"]["prefill_messages_file"]),
    ]
    .into_iter()
    .find(|s| !s.is_empty());
    let Some(path) = path else { return vec![] };
    let Ok(home) = home.canonicalize() else {
        return vec![];
    };
    let Ok(file) = home.join(path).canonicalize() else {
        return vec![];
    };
    if !file.starts_with(&home)
        || !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 8388608)
    {
        return vec![];
    }
    let Ok(raw) = std::fs::read_to_string(file) else {
        return vec![];
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}
fn allow_silence_value(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| {
        matches!(
            token(v).to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        )
        .then_some(false)
    })
}
pub struct Channel<'a> {
    pub platform_config: &'a Value,
    pub chat_id: &'a str,
    pub thread: Option<&'a str>,
    pub parent: Option<&'a str>,
}
impl Channel<'_> {
    pub fn channel_override(&self) -> &Value {
        [Some(self.chat_id), self.thread, self.parent]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .find_map(|key| {
                self.platform_config["channel_overrides"]
                    .get(key)
                    .filter(|v| v.is_object())
            })
            .unwrap_or(&Value::Null)
    }
    pub fn effective_allow_silence(&self) -> Option<bool> {
        allow_silence_value(&self.channel_override()["allow_silence"])
            .or_else(|| allow_silence_value(&self.platform_config["extra"]["allow_silence"]))
            .or_else(|| allow_silence_value(&self.platform_config["allow_silence"]))
    }
    pub fn silence_allowed_for_source(
        &self,
        kind: &str,
        expected: Option<bool>,
        result: &Value,
        shared: bool,
        notifications_suppressed: bool,
    ) -> bool {
        silence_allowed(
            kind,
            expected,
            self.effective_allow_silence()
                .unwrap_or(shared && notifications_suppressed),
            result,
        )
    }
    pub fn idle_compact_after_for_source(&self, cfg: &Value) -> u64 {
        unsigned(&self.channel_override()["idle_compact_after_seconds"])
            .or_else(|| unsigned(&cfg["compression"]["idle_compact_after_seconds"]))
            .unwrap_or(0)
    }
    pub fn model_for_channel<'b>(&'b self, default: &'b str) -> &'b str {
        let value = token(&self.channel_override()["model"]);
        if value.is_empty() {
            default
        } else {
            value
        }
    }
    pub fn system_prompt(&self) -> &str {
        token(&self.channel_override()["system_prompt"])
    }
}
pub fn resolve_session_reasoning_config<'a>(
    state: &'a SessionState,
    local: Option<&'a Value>,
    fallback: Option<&'a Value>,
) -> Option<&'a Value> {
    state
        .conversation
        .reasoning_override
        .as_ref()
        .or(local)
        .or(fallback)
}
pub fn resolve_session_service_tier<'a>(
    state: &'a SessionState,
    default: Option<&'a str>,
) -> Option<&'a str> {
    match &state.conversation.service_tier_override {
        Some(v) => v.as_str(),
        None => default,
    }
}
pub fn parse_reasoning_command_args(raw: &str) -> (String, bool) {
    let mut global = false;
    let input = raw.replace('—', "--");
    let value = input
        .split_whitespace()
        .map(|s| s.trim_matches(['\'', '"']))
        .filter(|s| {
            if *s == "--global" {
                global = true;
                false
            } else {
                true
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (value, global)
}
pub fn busy_modes_from_config(
    cfg: &Value,
    env: &PublicEnv,
    fallback: (&str, &str),
) -> (String, String) {
    let read = |name: &str, key: &str| {
        env.get(name)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| token(&cfg["display"][key]))
            .to_ascii_lowercase()
    };
    let input = read("AMATERAS_GATEWAY_BUSY_INPUT_MODE", "busy_input_mode");
    let text = read("AMATERAS_GATEWAY_BUSY_TEXT_MODE", "busy_text_mode");
    let known = matches!(input.as_str(), "queue" | "steer" | "interrupt");
    let text = match text.as_str() {
        "interrupt" | "queue" => text,
        _ if known => {
            if input == "queue" {
                "queue".into()
            } else {
                "interrupt".into()
            }
        }
        _ => fallback.1.into(),
    };
    (if known { input } else { fallback.0.into() }, text)
}
pub fn busy_text_timing_from_config(cfg: &Value, defaults: (f64, f64)) -> (f64, f64) {
    let read = |key: &str, default: f64| {
        let v = &cfg["display"][key];
        v.as_f64()
            .or_else(|| token(v).parse().ok())
            .filter(|s| s.is_finite() && *s >= 0.0)
            .unwrap_or(default)
    };
    (
        read("busy_text_debounce_seconds", defaults.0),
        read("busy_text_hard_cap_seconds", defaults.1),
    )
}
pub fn human_delay_from_config(cfg: &Value) -> Option<(u64, u64)> {
    let section = &cfg["human_delay"];
    match token(&section["mode"]).to_ascii_lowercase().as_str() {
        "off" | "" => None,
        "custom" => {
            let lo = unsigned(&section["min_ms"]).unwrap_or(DEFAULT_HUMAN_DELAY_RANGE_MS.0);
            let hi = unsigned(&section["max_ms"]).unwrap_or(DEFAULT_HUMAN_DELAY_RANGE_MS.1);
            Some(if lo <= hi {
                (lo, hi)
            } else {
                DEFAULT_HUMAN_DELAY_RANGE_MS
            })
        }
        _ => Some(DEFAULT_HUMAN_DELAY_RANGE_MS),
    }
}
pub fn agent_timeout(cfg: &Value, env: &PublicEnv, key: &str, default: f64) -> f64 {
    let v = &cfg["agent"][key];
    let raw = env
        .get(&format!("AMATERAS_{}", key.to_ascii_uppercase()))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    if raw.is_none() {
        if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
            return n.max(0.0);
        }
    }
    parse_timeout_keeping_zero(raw.or_else(|| v.as_str()), default, true)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_PREFILL_MESSAGES_FILE",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    Cfg {
        prefill_messages_file => "",
        agent_prefill_messages_file ["agent", "prefill_messages_file"] => "",
    }
    LoadGatewayConfig {
        agent_daybreak ["agent", "daybreak"],
        display_show_reasoning ["display", "show_reasoning"],
        gateway_signal_interrupt_grace_timeout ["gateway", "signal_interrupt_grace_timeout"],
        display_background_process_notifications ["display", "background_process_notifications"],
    }
    Config {
        display_busy_input_mode ["display", "busy_input_mode"] => "",
        display_busy_text_mode ["display", "busy_text_mode"] => "",
        human_delay_mode ["human_delay", "mode"] => "off",
    }
}

pub fn matches_dm_chat_types(value: &str) -> bool {
    matches!(value, "dm" | "private" | "direct" | "")
}

crate::native::inputs::fields! {
    Extra {
        allow_silence,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    GatewaySection {
        platforms,
    }
    Raw {
        gateway,
    }
    Section {
        channel_overrides,
    }
}

crate::native::inputs::required! {
    Section {
        channel_overrides,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        prefill_messages_file => "",
    }
    Merged {
        channel_overrides,
        extra,
    }
}
