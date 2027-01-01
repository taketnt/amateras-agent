//! Single-use HUD shortcut admission and post-action turn recording.
use super::session_surface::restore_surface;
use serde_json::{json, Value};

fn present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Array(a) => !a.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
    }
}
pub struct HudWords(Option<String>);
pub fn hud_words_scope(row: &Value) -> HudWords {
    let p = &row["payload"];
    let s = &p["surface_v1"];
    let plain = s["surface"] == "hud"
        && !present(&s["voice_aside"])
        && !present(&s["interrupted"])
        && !present(&row["batch_ids"])
        && restore_surface(s).is_ok()
        && p.as_object().is_some_and(|m| {
            m.iter().all(|(k, v)| {
                matches!(k.as_str(), "text" | "surface_v1" | "local_operator_v1")
                    || !present(v)
                    || (k == "cli_turn_v1" && *v == json!({"clarify_batch":true}))
            })
        });
    HudWords(p["text"].as_str().filter(|_| plain).map(str::to_owned))
}
pub struct TabRequest {
    pub text: String,
    pub command: Value,
    pub session_id: String,
}
impl HudWords {
    pub fn take(
        &mut self,
        sid: &str,
        offered: bool,
        interrupted: bool,
        surface_only: bool,
        parse: impl FnOnce(&str) -> Option<Value>,
        authorize_bound: impl FnOnce(&str, &Value) -> bool,
    ) -> Option<TabRequest> {
        let text = self.0.take()?;
        if sid.is_empty() || !offered || interrupted || !surface_only {
            return None;
        }
        let command = parse(&text)?;
        if !authorize_bound(sid, &command) {
            return None;
        }
        Some(TabRequest {
            text,
            command,
            session_id: sid.into(),
        })
    }
}
pub fn user_row(text: &str, kwargs: &Value) -> Value {
    let mut row = json!({"role":"user","content":text});
    for (to, from) in [
        ("display_metadata", "persist_user_display_metadata"),
        ("platform_message_id", "persist_user_platform_id"),
        ("timestamp", "persist_user_timestamp"),
        ("message_uid", "persist_user_message_uid"),
    ] {
        if !kwargs[from].is_null() {
            row[to] = kwargs[from].clone();
        }
    }
    row
}
pub fn hud_tab_result(
    request: TabRequest,
    reply: &str,
    history: &[Value],
    kwargs: &Value,
    interrupted: bool,
    owns_lease: impl FnOnce(&str) -> bool,
    persist: impl FnOnce(&str, &[Value]) -> bool,
) -> Value {
    let mut messages = history.to_vec();
    messages.push(user_row(&request.text, kwargs));
    messages.push(json!({"role":"assistant","content":reply}));
    let owned = owns_lease(&request.session_id);
    let saved = owned && persist(&request.session_id, &messages);
    let stopped = interrupted || !owned;
    let mut out = json!({"final_response":reply,"messages":messages,"api_calls":0,"completed":!stopped,
        "interrupted":stopped,"failed":false,"turn_exit_reason":"hud_tab_switch"});
    if !saved {
        out["warning"] = json!("This tab switch could not be saved to the chat.");
    }
    out
}

crate::native::inputs::fields! {
    Kwargs {
        persist_user_platform_id,
        persist_user_timestamp,
        task_id,
    }
    Payload {
        surface_v1 || {},
        text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        batch_ids,
    }
}

crate::native::inputs::required! {
    Row {
        payload,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Direct {
        computer_use ["computer_use"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Surface {
        interrupted,
        surface,
    }
}

crate::native::inputs::assign! {
    Result {
        set_warning ["warning"] => "This tab switch could not be saved to the chat.",
    }
}

crate::native::inputs::checks! {
    Surface {
        has_interrupted ["interrupted"] truthy,
        surface_is_hud ["surface"] eq => "hud",
    }
}
