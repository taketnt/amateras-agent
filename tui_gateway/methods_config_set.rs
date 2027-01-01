//! Build a single compare-and-swap edit against the profile read for this request.
use super::contracts::config_free_tier_control::Preference;
use crate::{
    gateway::{
        session_controls::{invalid, ControlResult},
        session_tui_config::set_display,
    },
    hermes_cli::config_store::ConfigPatch,
    speech::voice::live_engines::normalize_voice_chat_mode,
};
use serde_json::{json, Value};

/// Name every affected leaf, including an unchanged managed leaf in a
/// multi-setting operation. Never replace the entire display mapping.
pub(super) fn prepare(
    cfg: &Value,
    key: Preference,
    value: &Value,
    skins: &[String],
) -> ControlResult<(ConfigPatch, Value)> {
    use Preference::*;
    let mut patch = ConfigPatch::default();
    if !key.accepts(value) {
        return Err(invalid());
    }
    let name = key.key();
    if matches!(key, Daybreak | VoiceChat) {
        let (field, new) = if key == Daybreak {
            let on = match value {
                Value::String(s) => matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                ),
                _ => value == true || value == 1,
            };
            ("agent.daybreak", json!(on))
        } else {
            (
                name,
                json!(
                    normalize_voice_chat_mode(value.as_str().ok_or_else(invalid)?)
                        .ok_or_else(invalid)?
                ),
            )
        };
        patch.set.insert(field.to_owned(), new.clone());
        return Ok((patch, json!({"key":name,"value":new})));
    }
    let mut display = cfg.get("display").cloned().unwrap_or_else(|| json!({}));
    let mut result = set_display(&mut display, name, value, |field, word| {
        field == "indicator" || skins.iter().any(|skin| skin == word)
    })?;
    result["key"] = json!(name);
    let mut add = |field: &str| {
        patch
            .set
            .insert(format!("display.{field}"), display[field].clone());
    };
    match key {
        Density => add("tui_compact"),
        Mouse => add("mouse_tracking"),
        Theme => add("tui_theme"),
        Indicator => add("tui_status_indicator"),
        Statusbar => add("tui_statusbar"),
        Focus => {
            if value.as_str().is_some_and(|s| {
                matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "status" | "show" | "?"
                )
            }) {
                return Ok((patch, result));
            }
            add("focus_view");
            add("tool_progress");
            if display["focus_view"] == true {
                add("focus_saved_tool_progress");
            }
        }
        Thinking => {
            add("thinking_mode");
            add("details_mode");
        }
        Details => {
            add("details_mode");
            for section in Preference::ALL.iter().filter_map(|k| k.section()) {
                patch.set.insert(
                    format!("display.sections.{section}"),
                    display["sections"][section].clone(),
                );
            }
        }
        ThinkingDetails | ToolDetails | ActivityDetails | SubagentDetails => {
            let section = key.section().ok_or_else(invalid)?;
            let path = format!("display.sections.{section}");
            if let Some(v) = display["sections"].get(section) {
                patch.set.insert(path, v.clone());
            } else if cfg["display"]["sections"].get(section).is_some() {
                patch.unset.push(path);
            }
        }
        Skin | Battery | Timestamps => add(name),
        Reactions | Tips | Tours => add(&name[8..]),
        Daybreak | VoiceChat => return Err(invalid()),
    }
    Ok((patch, result))
}
