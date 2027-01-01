//! Per-turn reply surfaces and client metadata. State is explicit and task-local.
use super::session_controls::{fields, invalid, ControlResult};
use crate::{
    persistence::authority::vocabulary::REPLY_SURFACES,
    session_rules::voice_transcripts::VOICE_CONTEXT_LIMIT,
};
use serde_json::{json, Value};
pub const SURFACES: [&str; 5] = ["cli", "tui", "desktop", "hud", "voice-live"];
const SUBMIT: [&str; 6] = [
    "surface",
    "voice_context",
    "interrupted",
    "voice_turn",
    "voice_aside",
    "hud_origin",
];
pub fn submit_surface_fields(p: &Value) -> Value {
    let mut out = json!({});
    for key in SUBMIT {
        if let Some(v) = p.get(key) {
            out[key] = v.clone();
        }
    }
    out
}
pub fn normalized_client(v: &Value) -> ControlResult {
    fields(v, &["name", "version", "kind"])?;
    let name = v["name"].as_str().ok_or_else(invalid)?;
    if !(1..=64).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
    {
        return Err(invalid());
    }
    let mut out = json!({"name":name});
    if let Some(version) = v.get("version") {
        if !version
            .as_str()
            .is_some_and(|s| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err(invalid());
        }
        out["version"] = version.clone();
    }
    if let Some(kind) = v.get("kind") {
        let s = kind
            .as_str()
            .filter(|s| (1..=32).contains(&s.chars().count()))
            .ok_or_else(invalid)?;
        if matches!(s, "desktop" | "webapp" | "tui" | "mobile") {
            out["kind"] = kind.clone();
        }
    }
    Ok(out)
}
pub fn admit_surface(params: &Value) -> ControlResult {
    if !params.is_object() {
        return Err(invalid());
    }
    let mut out = json!({});
    if !params["surface"].is_null() {
        let s = params["surface"]
            .as_str()
            .filter(|s| SURFACES.contains(s))
            .ok_or_else(invalid)?;
        out["surface"] = json!(s);
    }
    if !params["voice_context"].is_null() {
        if params["surface"] != "voice-live" {
            return Err(invalid());
        }
        let text = params["voice_context"].as_str().ok_or_else(invalid)?;
        if !text.is_empty() {
            out["voice_context"] = json!(text
                .chars()
                .skip(text.chars().count().saturating_sub(VOICE_CONTEXT_LIMIT))
                .collect::<String>());
        }
    }
    for k in ["interrupted", "voice_turn", "hud_origin"] {
        if !params[k].is_null() && params[k].as_bool().ok_or_else(invalid)? {
            out[k] = json!(true);
        }
    }
    if out["hud_origin"] == true && out["surface"] != "voice-live" {
        return Err(invalid());
    }
    let aside = &params["voice_aside"];
    if !aside.is_null() {
        fields(aside, &["spoken", "mode"])?;
        if aside["spoken"].as_bool().ok_or_else(invalid)? {
            if !matches!(aside["mode"].as_str(), Some("live" | "chained")) {
                return Err(invalid());
            }
            out["voice_aside"] = aside.clone();
        }
    }
    if !params["client"].is_null() {
        out["client"] = normalized_client(&params["client"])?;
    }
    if out == json!({}) {
        Ok(out)
    } else {
        Ok(json!({"surface_v1":out}))
    }
}
pub fn restore_surface(v: &Value) -> ControlResult {
    if !v.is_object() || admit_surface(v)?["surface_v1"] != *v {
        return Err(invalid());
    }
    Ok(v.clone())
}
pub fn execution_surface_row(row: &Value, platform: &str, canonical_bot_chat: bool) -> Value {
    let mut out = row.clone();
    if canonical_bot_chat
        && REPLY_SURFACES.contains(&platform)
        && out["payload"]["surface_v1"]["surface"]
            .as_str()
            .is_some_and(|s| REPLY_SURFACES.contains(&s))
    {
        out["payload"]["surface_v1"]["surface"] = json!(platform);
    }
    out
}
pub struct SurfaceTurn(Value);
impl SurfaceTurn {
    pub fn new(value: Option<&Value>) -> ControlResult<Self> {
        Ok(Self(match value {
            Some(v) => restore_surface(v)?,
            None => json!({}),
        }))
    }
    pub fn voice_turn(&self) -> bool {
        self.0["voice_turn"] == true
    }
    pub fn client(&self, bound: Option<&Value>) -> ControlResult<Option<Value>> {
        bound
            .or_else(|| self.0.get("client"))
            .map(normalized_client)
            .transpose()
    }
    pub fn surface_note(
        &self,
        interrupted: &str,
        hud: &str,
        voice: impl FnOnce(&str) -> String,
    ) -> String {
        let mut notes = Vec::new();
        if self.0["interrupted"] == true && !interrupted.is_empty() {
            notes.push(interrupted.to_owned());
        }
        let note = match self.0["surface"].as_str() {
            Some("hud") => hud.to_owned(),
            Some("voice-live") => voice(self.0["voice_context"].as_str().unwrap_or("")),
            _ => String::new(),
        };
        if !note.is_empty() {
            notes.push(note);
        }
        notes.join("\n\n")
    }
    pub fn arm_surface_turn(
        &self,
        launch: &str,
        voice_turn: bool,
        spoken_reply: bool,
        notes: &[String],
    ) -> Value {
        let surface = self.0["surface"].as_str().unwrap_or(launch);
        let reply = REPLY_SURFACES.contains(&launch).then_some(
            if matches!(surface, "hud" | "voice-live") {
                ""
            } else {
                surface
            },
        );
        let live = surface == "voice-live";
        json!({"_reply_surface":reply,"_voice_turn_pending":voice_turn||self.voice_turn(),"_voice_reasoning_only_pending":live,
            "_voice_live_transcript":if live{self.0["voice_context"].as_str().unwrap_or("")}else{""},
            "_spoken_reply_pending":spoken_reply||self.voice_turn(),"_voice_aside_pending":self.0["voice_aside"]["mode"],
            "hud_turn":surface=="hud"||self.0["hud_origin"]==true,
            "_gateway_turn_context_notes":notes.iter().filter(|s|!s.is_empty()).cloned().collect::<Vec<_>>().join("\n\n")})
    }
}

crate::native::inputs::fields! {
    Params {
        client,
    }
}

crate::native::inputs::required! {
    Row {
        payload,
    }
    Surface {
        surface,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Committed {
        interrupted,
        surface,
    }
    Surface {
        surface,
    }
}

crate::native::inputs::assign! {
    Committed {
        set_client ["client"],
        set_hud_origin ["hud_origin"] => true,
        set_interrupted ["interrupted"] => true,
        set_surface ["surface"],
    }
}

crate::native::inputs::checks! {
    Committed {
        has_interrupted ["interrupted"] truthy,
        surface_is_hud ["surface"] eq => "hud",
    }
}
