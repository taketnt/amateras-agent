//! Link an authorized Responses request to a durable API admission without dispatching it.
use super::{api_server_authority_runs::run_admission, api_server_response_store::ResponseStore};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub fn request_id(scope: &str, key: &str) -> String {
    format!("responses:{scope}:{key}")
}
pub fn durable_session_id(scope: &str, key: &str) -> String {
    format!(
        "response-{:x}",
        Sha256::digest(format!("{scope}\0{key}").as_bytes())
    )
}
fn quoted(s: &str) -> String {
    use std::fmt::Write;
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = quote.to_string();
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote || c == '\\' => {
                out.push('\\');
                out.push(c)
            }
            c if c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
}
pub fn request_binding(fingerprint: &str, declared: Option<&str>) -> String {
    let body = format!(
        "{{'request': {}, 'declared_session_key': {}}}",
        quoted(fingerprint),
        declared.map(quoted).unwrap_or_else(|| "None".into())
    );
    format!("{:x}", Sha256::digest(body.as_bytes()))
}
pub fn find_admission(
    db: &Connection,
    store: &ResponseStore,
    key: &str,
    request: &str,
) -> Result<Option<Value>, &'static str> {
    let alias = store
        .request_admission(key)
        .map_err(|_| "storage_unavailable")?;
    let row = run_admission(db, request, alias.as_deref()).map_err(|e| match e {
        rusqlite::Error::InvalidQuery => "admission_conflict",
        _ => "storage_unavailable",
    })?;
    let Some(row) = row else {
        return if alias.is_some() {
            Err("admission_conflict")
        } else {
            Ok(None)
        };
    };
    let fields = required_inputs::Row(&row);
    if fields.principal_id().map_err(|_| "permission_denied")? != "api"
        || fields.request_id().map_err(|_| "permission_denied")? != request
    {
        return Err("permission_denied");
    }
    if store
        .request_created_at(key)
        .map_err(|_| "storage_unavailable")?
        .is_none()
    {
        return Err("admission_conflict");
    }
    let id = fields
        .admission_id()
        .map_err(|_| "admission_conflict")?
        .as_str()
        .ok_or("admission_conflict")?;
    store
        .bind_request_admission(key, id)
        .map_err(|_| "admission_conflict")?;
    Ok(Some(row))
}
pub fn admitted_context(row: &Value, replay: bool) -> Result<Value, &'static str> {
    let fields = required_inputs::Row(row);
    let payload = fields.payload().map_err(|_| "permission_denied")?;
    let data = &payload["api_turn_v1"];
    let settings = &data["settings"];
    if fields.principal_id().map_err(|_| "permission_denied")? != "api" || !data.is_object() {
        return Err("permission_denied");
    }
    if data
        .get("media")
        .is_some_and(|m| !m.is_null() && !m.as_array().is_some_and(Vec::is_empty))
    {
        return Err("media_requires_rehydration");
    }
    Ok(
        json!({"session_id":row["target_session_id"],"user_message":payload["text"],
        "conversation_history":data["history"].as_array().cloned().unwrap_or_default(),
        "instructions":settings["ephemeral_system_prompt"],"run_kwargs":{},
        "selection":{"route":settings["route"],"requested_model":settings["requested_model"],"requested_provider":settings["requested_provider"]},
        "terminal_replay":replay || row["status"]=="terminal"}),
    )
}
/// The caller authenticates ownership before passing the scoped previous response.
pub fn prepare_context(
    body: &Value,
    messages: &[Value],
    prior: Option<&Value>,
    selected_session: &str,
) -> Result<Value, &'static str> {
    let (last, earlier) = messages.split_last().ok_or("missing_user_message")?;
    let user = &last["content"];
    if last["role"] != "user"
        || !(user.as_str().is_some_and(|s| !s.trim().is_empty())
            || user.as_array().is_some_and(|a| {
                a.iter().any(|p| {
                    p["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                        || p.get("image_url").is_some()
                        || p.get("input_audio").is_some()
                })
            }))
    {
        return Err("missing_user_message");
    }
    let fields = wire_inputs::Body(body);
    let mut history = fields
        .conversation_history()
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut instructions = fields.instructions().clone();
    if history.is_empty() {
        if let Some(prev) = prior {
            history = prev["conversation_history"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if instructions.is_null() {
                instructions = prev["instructions"].clone()
            }
        } else if fields.previous_response_id().is_string() {
            return Err("previous_response_not_found");
        }
    }
    history.extend_from_slice(earlier);
    if fields.truncation() == "auto" {
        super::api_server::auto_truncate_response_history(
            &mut history,
            super::api_server::RESPONSES_AUTO_TRUNCATION_HISTORY_LIMIT,
        );
    }
    Ok(
        json!({"session_id":selected_session,"conversation_history":history,"user_message":user,"instructions":instructions}),
    )
}

crate::hermes_cli::config::readers! {
    Settings {
        ephemeral_system_prompt,
    }
}

crate::native::inputs::fields! {
    Body {
        conversation,
        conversation_history,
        instructions,
        model,
        previous_response_id,
        truncation,
    }
    Payload {
        text => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        history || [],
        media,
        settings => {},
    }
}

crate::native::inputs::required! {
    Body {
        conversation,
        conversation_history,
        input,
    }
    Row {
        admission_id,
        payload,
        principal_id,
        request_id,
        status,
        target_session_id,
    }
    RunKwargs {
        gateway_session_key,
        walked_from,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    RunKwargs {
        walked_from ["walked_from"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        api_turn_v1 => {},
    }
    Settings {
        ephemeral_system_prompt,
    }
    Stored {
        conversation_history => [],
        instructions,
        session_id,
    }
}

crate::native::inputs::assign! {
    RunKwargs {
        set_walked_from ["walked_from"],
    }
}

crate::native::inputs::checks! {
    Body {
        has_conversation ["conversation"] truthy,
        has_conversation_history ["conversation_history"] truthy,
        truncation_is_auto ["truncation"] eq => "auto",
    }
}
