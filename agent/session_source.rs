//! Environment and active-parent state are supplied by the current turn.
use serde_json::Value;

pub const UI_TRANSPORT_SOURCES: [&str; 2] = ["tui", "desktop"];
pub const ONESHOT_SOURCE: &str = "oneshot";
pub const CLI_FAMILY_SOURCES: [&str; 2] = ["cli", ONESHOT_SOURCE];
pub const DAYBREAK_SOURCES: [&str; 3] = ["tui", "desktop", "cli"];
pub const ATTENDED_SOURCES: [&str; 4] = ["tui", "desktop", "cli", "acp"];
pub fn create_surface(source: &str) -> &str {
    if source == "desktop" {
        "gui"
    } else {
        source
    }
}
pub fn session_source_for<'a>(platform: Option<&'a str>, env: &'a Value) -> &'a str {
    let platform = platform.filter(|s| !s.is_empty()).unwrap_or("cli");
    let mut source = env["AMATERAS_SESSION_SOURCE"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let single = env["AMATERAS_SINGLE_QUERY_SESSION"] == "1";
    if single
        && env["AMATERAS_SESSION_SOURCE_EXPLICIT"] != "1"
        && UI_TRANSPORT_SOURCES.contains(&source)
    {
        source = "";
    }
    if !source.is_empty() {
        source
    } else if single && platform == "cli" {
        ONESHOT_SOURCE
    } else {
        platform
    }
}
pub fn turn_daybreak_surface(active_parent: &Value) -> Option<bool> {
    active_parent["daybreak_surface"].as_bool()
}
pub fn is_attended(platform: Option<&str>, env: &Value, finite_turn_required: bool) -> bool {
    !matches!(platform, None | Some("" | "subagent"))
        && !finite_turn_required
        && ATTENDED_SOURCES.contains(&session_source_for(platform, env))
}
