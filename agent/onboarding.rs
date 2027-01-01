//! First-contact notices. The caller owns atomic profile configuration persistence.
pub use super::onboarding_record::observe_tool_result;
use serde_json::{json, Value};
use std::path::Path;

pub const BUSY_INPUT_FLAG: &str = "busy_input_prompt";
pub const TOOL_PROGRESS_FLAG: &str = "tool_progress_prompt";
pub const OPENCLAW_RESIDUE_FLAG: &str = "openclaw_residue_cleanup";
pub const PROFILE_BUILD_FLAG: &str = "profile_build_offered";
pub fn busy_input_hint_cli(mode: &str) -> &'static str {
    match mode{
        "queue"=>"(tip) Queued for the next turn. Use /busy interrupt to interrupt or /busy steer to guide the current run. This tip only shows once.",
        "steer"=>"(tip) Your message arrives after the next tool call. Use /busy interrupt or /busy queue to change this. This tip only shows once.",
        "redirect"=>"(tip) Your correction redirected the current run and kept completed work. Use /stop to cancel or /busy queue for a separate turn. This tip only shows once.",
        _=>"(tip) Your message interrupted the current run. Use /busy queue for a separate turn or /busy steer to guide this run. This tip only shows once."
    }
}
pub fn busy_input_hint_gateway(mode: &str) -> &'static str {
    match mode{
        "queue"=>"💡 First-time tip — I queued your message. Send `/busy interrupt` to interrupt or `/busy status` to check.",
        "steer"=>"💡 First-time tip — Your message arrives after the next tool call. Send `/busy interrupt`, `/busy queue`, or `/busy status`.",
        "redirect"=>"💡 First-time tip — I redirected the current task and kept completed work. Send `/stop` to cancel, `/busy queue` for a separate turn, or `/busy status` to check.",
        _=>"💡 First-time tip — I interrupted the current task. Send `/busy queue` for a separate turn, `/busy steer` to guide this run, or `/busy status` to check."
    }
}
pub fn tool_progress_hint_cli() -> &'static str {
    "(tip) That tool ran for a while. Use /verbose to cycle tool progress (all -> new -> off -> verbose). This tip only shows once."
}
pub fn tool_progress_hint_gateway() -> &'static str {
    "💡 First-time tip — Use `/verbose` to cycle tool progress (all → new → off)."
}
pub fn detect_openclaw_residue(home: &Path) -> bool {
    home.join(".openclaw").is_dir()
}
pub fn openclaw_residue_hint_cli() -> &'static str {
    "Found ~/.openclaw/. Back up and migrate your settings before archiving it. Moving it will stop OpenClaw from working."
}
pub fn profile_build_mode(config: &Value) -> &'static str {
    if config["onboarding"]["profile_build"]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("off"))
    {
        "off"
    } else {
        "ask"
    }
}
pub fn is_seen(config: &Value, flag: &str) -> bool {
    match &config["onboarding"]["seen"][flag] {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
pub fn mark_seen(config: &mut Value, flag: &str, save: impl FnOnce(&Value) -> bool) -> bool {
    if !config.is_object() || flag.is_empty() {
        return false;
    }
    if config["onboarding"]["seen"][flag] == true {
        return true;
    }
    let mut next = config.clone();
    if !next["onboarding"].is_object() {
        next["onboarding"] = json!({})
    }
    if !next["onboarding"]["seen"].is_object() {
        next["onboarding"]["seen"] = json!({})
    }
    next["onboarding"]["seen"][flag] = json!(true);
    if !save(&next) {
        return false;
    }
    *config = next;
    true
}
pub const TASK_FIRST_CLAUSE: &str =
    "Complete the user's actual request first. Add the introduction only at the end of that reply.";
pub const PLAIN_INTRO_NOTE:&str="[System note: First contact. Complete the user's request first. Then introduce yourself briefly and mention /help for commands.]";
pub fn profile_build_directive() -> String {
    format!("[System note: First contact. {TASK_FIRST_CLAUSE} Introduce yourself briefly and mention /help. Offer an optional short profile now or later. If accepted, ask what name, work and working preferences they want to share. Before each lookup explain its purpose and obtain explicit consent. Never read connected accounts silently. Only save confirmed durable facts in user memory with permission. Stop immediately if declined.]")
}
pub fn first_contact_turn_note(
    config: &mut Value,
    history_empty: bool,
    prior_sessions: bool,
    run_active: bool,
    save: impl FnOnce(&Value) -> bool,
) -> Option<String> {
    if !history_empty || prior_sessions || run_active {
        return None;
    }
    if profile_build_mode(config) == "ask"
        && !is_seen(config, PROFILE_BUILD_FLAG)
        && mark_seen(config, PROFILE_BUILD_FLAG, save)
    {
        return Some(profile_build_directive());
    }
    Some(PLAIN_INTRO_NOTE.into())
}
#[test]
fn contact_is_opt_in_and_atomic() {
    let mut cfg = json!({});
    assert_eq!(
        first_contact_turn_note(&mut cfg, true, false, false, |_| false).as_deref(),
        Some(PLAIN_INTRO_NOTE)
    );
    assert!(!is_seen(&cfg, PROFILE_BUILD_FLAG));
    assert!(
        first_contact_turn_note(&mut cfg, true, false, false, |_| true)
            .unwrap()
            .contains("optional")
    );
    assert_eq!(
        first_contact_turn_note(&mut cfg, true, false, false, |_| panic!()).as_deref(),
        Some(PLAIN_INTRO_NOTE)
    );
}

crate::hermes_cli::config::readers! {
    Config {
        onboarding,
    }
    Cfg {
        onboarding,
    }
}

crate::native::inputs::required! {
    Cfg {
        onboarding,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        onboarding,
    }
    Config {
        onboarding,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_onboarding ["onboarding"] => {},
    }
}
