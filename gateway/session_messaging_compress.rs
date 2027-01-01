//! Manual compression for an authorized live messaging route.
use super::{
    session_messaging_picks::{refuse, Chat},
    session_mutation_compress::{compress_preview_fields, compress_request, CompressRequest},
};
use crate::persistence::{authority::runtime::ChatPickPreparation, core::errors::PersistenceError};
use serde_json::{json, Value};
use std::collections::HashSet;

pub fn is_chat_compress(platform: Option<&str>, operation: &str) -> bool {
    operation == "compress" && platform.is_some_and(|p| !p.is_empty() && p != "local")
}
pub struct RouteEntry {
    pub owner: String,
    pub target: String,
    pub key: String,
    pub busy: bool,
    pub settling: bool,
}
pub struct CompressionOutcome {
    pub status: String,
    pub after_id: String,
    pub text: String,
    pub message_count: Option<usize>,
}

/// The host holds the commit lock and supplies the explicitly requested compression operation.
pub fn apply_chat_compress(
    chat: &Chat<'_>,
    params: &Value,
    lookup: impl FnOnce() -> Result<RouteEntry, PersistenceError>,
    load: impl FnOnce(&str) -> Result<Vec<Value>, PersistenceError>,
    estimate: impl FnOnce(&[Value]) -> usize,
    compress: impl FnOnce(
        &RouteEntry,
        &[Value],
        &CompressRequest,
    ) -> Result<CompressionOutcome, PersistenceError>,
    publish: impl FnOnce(&str, &str, &Value),
) -> Result<Value, PersistenceError> {
    if !is_chat_compress(
        Some(chat.platform),
        params["operation"].as_str().unwrap_or_default(),
    ) {
        return Err(refuse("invalid_params"));
    }
    let request = compress_request(&params["payload"]).map_err(refuse)?;
    let (pick, key, digest, prepared) = chat.begin(params)?;
    let state = match prepared {
        ChatPickPreparation::Replay(saved) => return Ok(Value::Object(saved)),
        ChatPickPreparation::State(s) => s,
    };
    let route = lookup()?;
    if route.owner != chat.owner || route.target.is_empty() || route.key.is_empty() {
        return Err(refuse("stale_generation"));
    }
    if !request.preview {
        if route.busy || route.settling {
            return Err(refuse("session_busy"));
        }
        let mut checked = HashSet::new();
        for id in [chat.owner, route.target.as_str(), route.key.as_str()] {
            if !checked.insert(id) {
                continue;
            }
            match chat.runtime.pending_ledger_status(id)?.as_deref() {
                Some("unknown") => return Err(refuse("unknown_execution")),
                Some(_) => return Err(refuse("session_busy")),
                None => (),
            }
        }
    }
    let history = load(&route.target)?;
    let messages: Vec<_> = history
        .iter()
        .filter(|m| matches!(m["role"].as_str(), Some("user" | "assistant" | "tool")))
        .cloned()
        .collect();
    if request.preview {
        let mut preview = compress_preview_fields(&messages, &request, estimate(&messages));
        preview["session_id"] = json!(chat.session);
        preview["operation"] = json!("compress");
        return Ok(preview);
    }
    let mut result = json!({"session_id":chat.session,"operation":"compress","status":"noop",
        "target_session_id":route.target,"previous_target_session_id":route.target,
        "revision":state.revision,"execution_generation":state.generation,"message_count":messages.len(),
        "lines":["Not enough messages to compress."]});
    if history.len() < 4 {
        return Ok(result);
    }
    let outcome = compress(&route, &history, &request)?;
    if matches!(outcome.status.as_str(), "no_provider" | "failed") {
        return Err(refuse("compression_failed"));
    }
    let mut lines: Vec<_> = outcome.text.lines().filter(|s| !s.is_empty()).collect();
    if lines.is_empty() {
        lines.push(&outcome.text);
    }
    result["lines"] = json!(lines);
    if !outcome.after_id.is_empty() {
        result["target_session_id"] = json!(outcome.after_id);
    }
    if outcome.status != "compressed" {
        return Ok(result);
    }
    if outcome.after_id.is_empty() {
        return Err(refuse("compression_failed"));
    }
    result["status"] = json!("compressed");
    result["message_count"] = json!(outcome.message_count.unwrap_or(messages.len()));
    let saved = chat.commit(&pick, &key, &digest, &result)?;
    publish(chat.owner, "session.updated", &saved);
    Ok(saved)
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
    }
}

crate::native::inputs::required! {
    Params {
        expected_revision,
        operation,
        payload,
        request_id,
    }
}
