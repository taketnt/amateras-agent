//! Atomic owner-side setting edits. Managed keys are checked before committing.
use super::{
    session_busy_controls::BusyConfig,
    session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult},
};
use crate::{approval::yolo::SessionFlags, persistence::core::errors::AuthorityRefusal};
use serde_json::{json, Value};

const SECTIONS: [&str; 4] = ["thinking", "tools", "subagents", "activity"];
fn boolean(raw: &str) -> ControlResult<bool> {
    match raw {
        "on" | "yes" | "true" | "1" => Ok(true),
        "off" | "no" | "false" | "0" => Ok(false),
        _ => Err(invalid()),
    }
}
fn switch(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}
pub fn set_display(
    display: &mut Value,
    key: &str,
    v: &Value,
    allowed: impl Fn(&str, &str) -> bool,
) -> ControlResult {
    let raw = match v {
        Value::String(s) => s.trim().to_ascii_lowercase(),
        Value::Null => String::new(),
        _ => v.to_string(),
    };
    let s = raw.as_str();
    let flip = matches!(s, "" | "toggle");
    if !display.is_object() {
        return Err(invalid());
    }
    let (field, new) = match key {
        "density" | "timestamps" | "battery" => {
            let k = if key == "density" { "tui_compact" } else { key };
            let on = if flip {
                display[k] != true
            } else {
                boolean(s)?
            };
            display[k] = json!(on);
            return Ok(json!({"value":switch(on)}));
        }
        "statusbar" => (
            "tui_statusbar",
            match s {
                "" | "toggle" => {
                    if display["tui_statusbar"] == "off" || display["tui_statusbar"] == false {
                        "top"
                    } else {
                        "off"
                    }
                }
                "on" => "top",
                "off" | "top" | "bottom" => s,
                _ => return Err(invalid()),
            },
        ),
        "mouse" => (
            "mouse_tracking",
            match s {
                "" | "toggle" => {
                    if display["mouse_tracking"] == "off" {
                        "all"
                    } else {
                        "off"
                    }
                }
                "on" => "all",
                "off" | "all" | "scroll" => s,
                _ => return Err(invalid()),
            },
        ),
        "theme" if matches!(s, "auto" | "light" | "dark") => ("tui_theme", s),
        "indicator" if allowed(key, s) => ("tui_status_indicator", s),
        "skin" | "personality" if allowed(key, text(v)?.trim()) => (key, text(v)?.trim()),
        "focus" => {
            let current = display["focus_view"] == true;
            let mode = display["tool_progress"]
                .as_str()
                .unwrap_or("all")
                .to_owned();
            if s == "status" {
                return Ok(json!({"value":switch(current),"tool_progress":mode}));
            }
            let on = if flip { !current } else { boolean(s)? };
            if on && !current {
                display["focus_saved_tool_progress"] = json!(mode);
            }
            let effective = if on {
                "off".to_owned()
            } else {
                display["focus_saved_tool_progress"]
                    .as_str()
                    .unwrap_or("all")
                    .to_owned()
            };
            display["focus_view"] = json!(on);
            display["tool_progress"] = json!(effective);
            return Ok(json!({"value":switch(on),"tool_progress":effective}));
        }
        _ if key.starts_with("details_mode.") || key == "details_mode" => {
            let section = key.strip_prefix("details_mode.");
            if section.is_some_and(|name| !SECTIONS.contains(&name))
                || !(matches!(s, "hidden" | "expanded" | "collapsed")
                    || (section.is_some() && s.is_empty()))
            {
                return Err(invalid());
            }
            if !display["sections"].is_object() {
                display["sections"] = json!({});
            }
            if let Some(name) = section {
                if s.is_empty() {
                    if let Some(m) = display["sections"].as_object_mut() {
                        m.remove(name);
                    }
                } else {
                    display["sections"][name] = json!(s);
                }
            } else {
                display["details_mode"] = json!(s);
                for name in SECTIONS {
                    display["sections"][name] = json!(s);
                }
            }
            return Ok(json!({"value":s}));
        }
        "display.message_reactions" | "display.in_app_tips" | "display.in_app_tours" => {
            let on = boolean(s)?;
            display[&key[8..]] = json!(on);
            return Ok(json!({"value":on}));
        }
        _ => return Err(invalid()),
    };
    display[field] = json!(new);
    Ok(json!({"value":new}))
}

pub fn config_set(
    c: &AuthorityConnection,
    p: &Value,
    display: &mut Value,
    busy: &mut BusyConfig,
    flags: &mut SessionFlags,
    allowed: impl Fn(&str, &str) -> bool,
    commit: impl FnOnce(&str, &Value, &Value) -> ControlResult<()>,
) -> ControlResult {
    fields(p, &["session_id", "profile", "key", "value"])?;
    c.authorize("session:read", p)?;
    c.authorize("session:control", p)?;
    if p.get("session_id").is_some_and(|s| s != "") {
        c.session(p, "session:control")?;
    }
    let key = text(&p["key"])?;
    match key {
        "yolo" | "approvals.mode" | "approval_mode" => return Err(denied()),
        "busy" | "verbose" | "show_reasoning" | "model" | "service_tier" => {
            if key == "service_tier" && !allowed(key, text(&p["value"])?) {
                return Err(denied());
            }
            return busy.busy_config(c, p, true, flags, |_| Err(denied()));
        }
        "fast" => {
            let raw = p["value"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let current = busy.service_tier.as_str();
            if raw == "status" {
                c.session(p, "session:control")?;
                return Ok(json!({"key":key,"value":current}));
            }
            let mode = if matches!(raw.as_str(), "" | "toggle") {
                if matches!(current, "priority" | "fast" | "ultrafast") {
                    "normal"
                } else {
                    "fast"
                }
            } else {
                raw.as_str()
            };
            if !allowed(key, mode) {
                return Err(AuthorityRefusal::new("fast_unavailable"));
            }
            let mut request = p.clone();
            request["key"] = json!("service_tier");
            request["value"] = json!(mode);
            let mut response = busy.busy_config(c, &request, true, flags, |_| Err(denied()))?;
            response["key"] = json!(key);
            return Ok(response);
        }
        _ => {}
    }
    let mut changed = display.clone();
    let mut result = set_display(&mut changed, key, &p["value"], allowed)?;
    if changed != *display {
        commit(c.profile(), display, &changed)?;
        *display = changed;
    }
    result["key"] = json!(key);
    Ok(result)
}

crate::native::inputs::fields! {
    Params {
        scope => "session",
        value,
    }
}
