//! Profile and session configuration queries against local snapshots.
use super::{
    session_busy_controls::BusyConfig,
    session_controls::{fields, invalid, AuthorityConnection, ControlResult},
};
use crate::{
    approval::yolo::SessionFlags,
    persistence::core::{canonical::canonical_dumps, errors::AuthorityRefusal},
    providers::ADOPTED_PROVIDERS,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write;
pub const METHODS: [&str; 2] = ["config.get", "model.options"];
fn authorize<'a>(c: &AuthorityConnection, p: &'a Value) -> ControlResult<Option<&'a str>> {
    c.authorize("session:read", p)?;
    if let Some(s) = p.get("session_id") {
        if !s.is_string() {
            return Err(invalid());
        }
        if s != "" {
            return Ok(Some(c.session(p, "session:read")?));
        }
    }
    Ok(None)
}
pub fn mcp_revision(cfg: &Value) -> String {
    let compact = canonical_dumps(
        &json!({"mcp":cfg["mcp"],"mcp_servers":cfg["mcp_servers"],"tools":cfg["tools"]}),
    );
    let mut encoded = String::new();
    let (mut string, mut escaped) = (false, false);
    for c in compact.chars() {
        if c as u32 >= 127 {
            for n in c.encode_utf16(&mut [0u16; 2]) {
                let _ = write!(&mut encoded, "\\u{:04x}", *n);
            }
        } else {
            encoded.push(c);
            if !string && matches!(c, ':' | ',') {
                encoded.push(' ');
            }
        }
        if escaped {
            escaped = false
        } else if c == '\\' && string {
            escaped = true
        } else if c == '"' {
            string = !string
        }
    }
    format!("{:x}", Sha256::digest(encoded.as_bytes()))[..12].into()
}
fn local_display(cfg: &Value) -> Value {
    let mut display = cfg["display"].clone();
    for k in ["show_reasoning", "runtime_footer"] {
        let v = cfg["display"]["platforms"]["cli"][k].clone();
        if v.is_null() {
            continue;
        }
        if let (Some(old), Some(local)) = (display[k].as_object_mut(), v.as_object()) {
            old.extend(local.clone());
        } else {
            display[k] = v;
        }
    }
    display
}
/// The caller supplies a locally redacted effective config, never a raw profile document.
pub fn client_config(redacted: &Value) -> Value {
    let mut result = json!({"voice":{}});
    for k in [
        "approvals",
        "paste_collapse_threshold",
        "paste_collapse_char_threshold",
    ] {
        if let Some(v) = redacted.get(k) {
            result[k] = v.clone();
        }
    }
    if redacted["display"].is_object() {
        result["display"] = local_display(redacted);
    }
    for k in ["record_key", "submit_mode", "auto_tts"] {
        if let Some(v) = redacted["voice"].get(k) {
            result["voice"][k] = v.clone();
        }
    }
    result
}
/// No provider discovery. The owner supplies a snapshot and an already filtered model inventory.
pub trait ConfigHost {
    fn redacted_snapshot(&self, profile: &str, sid: Option<&str>) -> ControlResult;
    fn scoped_revision(&self, profile: &str, sid: Option<&str>) -> ControlResult<String>;
    fn project(&self, profile: &str, sid: Option<&str>, cwd: Option<&str>) -> ControlResult;
    fn local_models(
        &self,
        profile: &str,
        sid: Option<&str>,
        provider: &str,
        flags: &Value,
    ) -> ControlResult<Vec<String>>;
}
pub fn config_get(
    c: &AuthorityConnection,
    p: &Value,
    host: &impl ConfigHost,
    busy: Option<(&mut BusyConfig, &mut SessionFlags)>,
) -> ControlResult {
    fields(p, &["session_id", "profile", "key", "cwd"])?;
    let sid = authorize(c, p)?;
    let key = p["key"].as_str().ok_or_else(invalid)?;
    if p.get("cwd").is_some() && (key != "project" || !p["cwd"].is_string()) {
        return Err(invalid());
    }
    if matches!(key, "busy" | "verbose" | "yolo" | "show_reasoning") {
        let (settings, flags) = busy.ok_or_else(invalid)?;
        return settings.busy_config(c, p, false, flags, |_| Err(invalid()));
    }
    let snap = host.redacted_snapshot(c.profile(), sid)?;
    let cfg = &snap["config"];
    let display = local_display(cfg);
    let tier = snap["service_tier"]
        .as_str()
        .or_else(|| cfg["agent"]["service_tier"].as_str())
        .unwrap_or("normal");
    let value = |v: &Value, default: &str| json!({"value":v.as_str().unwrap_or(default)});
    Ok(match key {
        "full" => json!({"config":client_config(cfg)}),
        "mtime" => json!({"mtime":snap["mtime"],"mcp_rev":host.scoped_revision(c.profile(),sid)?}),
        "voice" if sid.is_some() => value(&snap["voice_mode"], "off"),
        "fast" => {
            json!({"value":match tier{"priority"=>"fast","ultrafast"=>"ultrafast",_=>"normal"}})
        }
        "service_tier" if sid.is_some() => {
            json!({"value":tier,"options":snap["service_tier_options"]})
        }
        "reasoning" => {
            let r = &snap["reasoning_config"];
            let mut effort = if r["enabled"] == false {
                "none"
            } else {
                r["effort"].as_str().unwrap_or("medium")
            };
            if effort == "persistent" && sid.is_some() {
                effort = snap["persistent_status_label"].as_str().unwrap_or(effort);
            }
            json!({"value":effort,"display":if display["show_reasoning"]==false{"hide"}else{"show"}})
        }
        "daybreak" => json!({"value":cfg["agent"]["daybreak"]==true}),
        "skin" => value(&display["skin"], "default"),
        "theme" => value(&display["tui_theme"], "auto"),
        "indicator" => value(&display["tui_status_indicator"], "kaomoji"),
        "details_mode" => value(&display["details_mode"], "collapsed"),
        "approvals.mode" | "approval_mode" => value(&snap["approval_mode"], "manual"),
        "project" => host.project(c.profile(), sid, p["cwd"].as_str())?,
        "profile" => json!({"home":snap["home"],"display":snap["home"]}),
        _ => return Err(invalid()),
    })
}
pub fn model_options(c: &AuthorityConnection, p: &Value, host: &impl ConfigHost) -> ControlResult {
    fields(
        p,
        &[
            "profile",
            "session_id",
            "explicit_only",
            "include_unconfigured",
            "refresh",
            "picker_usage",
        ],
    )?;
    for k in [
        "explicit_only",
        "include_unconfigured",
        "refresh",
        "picker_usage",
    ] {
        if p.get(k).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid());
        }
    }
    let sid = authorize(c, p)?;
    let mut providers = Vec::new();
    for &slug in ADOPTED_PROVIDERS {
        let names = host.local_models(c.profile(), sid, slug, p)?;
        if !names.is_empty() || p["include_unconfigured"] == true {
            providers.push(json!({"provider":slug,"models":names}));
        }
    }
    Ok(json!({"providers":providers}))
}
pub trait VoiceStore {
    fn voice_mode(&self, profile: &str, sid: &str) -> Option<String>;
    fn save_mode(&mut self, profile: &str, sid: &str, mode: &str) -> ControlResult<bool>;
    fn stop_local_capture(&mut self, profile: &str, sid: &str);
}
pub fn local_voice_enabled(store: &impl VoiceStore, profile: &str, sid: &str) -> Option<bool> {
    if sid.is_empty() {
        return None;
    }
    store.voice_mode(profile, sid).map(|mode| mode != "off")
}
pub fn set_local_voice_mode(
    c: &AuthorityConnection,
    p: &Value,
    store: &mut impl VoiceStore,
    mode: &str,
) -> ControlResult<bool> {
    let sid = c.session(p, "session:control")?;
    if mode.is_empty() {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    let changed = store.save_mode(c.profile(), sid, mode)?;
    if changed && mode == "off" {
        store.stop_local_capture(c.profile(), sid);
    }
    Ok(changed)
}

crate::hermes_cli::config::readers! {
    Cfg {
        display,
        agent_daybreak ["agent", "daybreak"],
        agent_service_tier ["agent", "service_tier"],
        terminal_cwd ["terminal", "cwd"],
    }
}

crate::native::inputs::fields! {
    Params {
        cwd,
        profile,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        details_mode => "collapsed",
        skin => "default",
        tui_theme => "auto",
    }
    Value {
        enabled,
    }
}

crate::native::inputs::required! {
    Params {
        cwd,
        profile,
    }
    Result {
        display,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        cwd ["cwd"],
    }
    Result {
        display ["display"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        agent => {},
        terminal => {},
    }
    Params {
        key,
    }
}

crate::native::inputs::assign! {
    Result {
        set_display ["display"],
    }
}

crate::native::inputs::checks! {
    Params {
        has_profile ["profile"] truthy,
    }
}
