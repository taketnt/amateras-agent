//! Preserve an input that was interrupted before the runtime could commit it.
use super::{
    response_filters::persisted_user_metadata_for_event, session_display::TurnDisplay,
    session_transcript::has_platform_message_id,
};
use rusqlite::{Connection, Result};
use serde_json::{json, Value};
pub const STOPPED_BEFORE_START_EXIT: &str = "stopped_before_start";
pub fn user_transcript_entry(
    display: &TurnDisplay,
    event: &Value,
    prepared: &Value,
    ts: f64,
) -> Value {
    let content = if prepared["persist_user_message"].is_null() {
        &prepared["message_text"]
    } else {
        &prepared["persist_user_message"]
    };
    let mut entry = json!({"role":"user","content":content,"timestamp":prepared["persist_user_timestamp"].as_f64().unwrap_or(ts)});
    if let Some(kind) = prepared["persist_user_display_kind"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        entry["display_kind"] = json!(kind)
    }
    let mut meta = json!({});
    if let Some(owner) = prepared["persistence_owner"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        meta["gateway_input_owner"] = json!(owner)
    }
    if let Some(fields) = persisted_user_metadata_for_event(display, event).as_object() {
        for (key, value) in fields {
            meta[key.as_str()] = value.clone()
        }
    }
    if meta.as_object().is_some_and(|o| !o.is_empty()) {
        entry["display_metadata"] = meta
    }
    if let Some(id) = event["message_id"].as_str().filter(|s| !s.is_empty()) {
        entry["message_id"] = json!(id)
    }
    entry
}
pub trait UnrunStore {
    fn connection(&self) -> &Connection;
    fn next_owner(&self) -> String;
    fn append(&self, sid: &str, row: &Value) -> Result<()>;
    fn retain_for_display(&self, sid: &str, owner: &str, notice: &str) -> Result<bool>;
    fn close_failed(&self, sid: &str, notice: &str) -> Result<()>;
    fn failure_notice(&self, result: &Value) -> String;
}
pub fn persist_unrun_turn(
    store: &impl UnrunStore,
    sid: &str,
    mut entry: Value,
    result: &mut Value,
    interrupted: bool,
) -> Result<bool> {
    let stopped = result["turn_exit_reason"] == STOPPED_BEFORE_START_EXIT;
    if result["agent_persisted"] != false || !(stopped || interrupted && result["failed"] == true) {
        return Ok(false);
    }
    if entry["content"].is_null() || entry["content"] == "" {
        return Ok(false);
    }
    if let Some(id) = entry["message_id"].as_str().filter(|s| !s.is_empty()) {
        if has_platform_message_id(store.connection(), sid, id)? {
            result["agent_persisted"] = json!(true);
            return Ok(false);
        }
    }
    let owner = entry["display_metadata"]["gateway_input_owner"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| store.next_owner());
    if !entry["display_metadata"].is_object() {
        entry["display_metadata"] = json!({})
    }
    entry["display_metadata"]["gateway_input_owner"] = json!(owner);
    let notice = if stopped {
        result["final_response"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    } else {
        store.failure_notice(result)
    };
    store.append(sid, &entry)?;
    result["agent_persisted"] = json!(true);
    if stopped
        && entry["display_kind"].is_null()
        && store
            .retain_for_display(sid, &owner, &notice)
            .unwrap_or(false)
    {
        return Ok(true);
    }
    store.close_failed(sid, &notice)?;
    if stopped {
        result["stored_notice"] = json!(notice)
    }
    Ok(true)
}

crate::native::inputs::fields! {
    Msg {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        already_sent,
        compression_deferred,
        compression_exhausted,
        context_length || null,
        current_turn_user_idx,
        delivery_uncertain,
        error => "processing incomplete",
        failed,
        failure_reason,
        failure_resets_at,
        history_offset => 0,
        interrupted,
        last_reasoning,
        media_already_delivered,
        persisted_turn || {},
        provider => "",
        refused_turn_boundary_row_id,
        requested_model,
        response_previewed,
        served_model,
        session_id,
        silenced,
        tools => [],
        turn_exit_reason,
        usage_limit,
        usage_window_message,
    }
    Result {
        agent_persisted,
        failed,
        turn_exit_reason,
    }
    Row {
        content,
        display_kind,
        display_metadata || {},
        message_id,
    }
}

pub const ENDED_SETUP_WRITE_WAIT_S: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        content,
        role,
        timestamp,
    }
    Receipt {
        final_response,
    }
}

crate::native::inputs::required! {
    AgentResult {
        session_id,
        silenced,
        usage_limit,
    }
    Captured {
        result,
    }
    Metadata {
        gateway_input_owner,
    }
    Result {
        final_response,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AgentResult {
        queued_terminal_inbound_id ["queued_terminal_inbound_id"],
    }
    Entry {
        message_id ["message_id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    AgentResult {
        already_sent_or_response_previewed ["already_sent", "response_previewed"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentResult {
        last_prompt_tokens => 0,
    }
    Captured {
        result,
    }
}

crate::native::inputs::assign! {
    Captured {
        set_runtime_footer ["runtime_footer"],
        set_stored_notice ["stored_notice"],
    }
    Entry {
        set_message_id ["message_id"],
    }
    Receipt {
        set_final_response ["final_response"],
        set_silenced ["silenced"],
    }
    Result {
        set_agent_persisted ["agent_persisted"] => true,
    }
}

crate::native::inputs::checks! {
    AgentResult {
        failure_reason_is_content_policy_blocked ["failure_reason"] eq => "content_policy_blocked",
        has_already_sent ["already_sent"] truthy,
        has_compression_deferred ["compression_deferred"] truthy,
        has_compression_exhausted ["compression_exhausted"] truthy,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        has_session_id ["session_id"] truthy,
        turn_exit_reason_is_context_compression_timeout ["turn_exit_reason"] eq => "context_compression_timeout",
    }
    Last {
        role_is_not_assistant ["role"] ne => "assistant",
        timestamp_is_null ["timestamp"] eq => null,
    }
    Msg {
        role_is_system ["role"] eq => "system",
        role_is_user ["role"] eq => "user",
    }
    Result {
        agent_persisted_is_not_false ["agent_persisted"] ne => false,
    }
    Row {
        has_content ["content"] truthy,
    }
}

crate::native::inputs::normalized! {
    AgentResult {
        model_strip ["model"] trim true true => "",
    }
}
