//! Turn state, preflight bounds, and non-destructive request projection.
use serde_json::{json, Value};
pub const PRE_LLM_BLOCK_EXIT_REASON: &str = "blocked_by_plugin_pre_llm_call";
pub const PRE_LLM_BLOCK_WITHHELD_PROMPT: &str =
    "[Message withheld: a pre_llm_call policy hook blocked it.]";

#[derive(Default)]
pub struct TurnContext {
    pub user_message: Value,
    pub original_user_message: Value,
    pub messages: Vec<Value>,
    pub conversation_history: Vec<Value>,
    pub active_system_prompt: String,
    pub effective_task_id: String,
    pub turn_id: String,
    pub turn_uid: String,
    pub current_turn_user_idx: Option<usize>,
    pub should_review_memory: bool,
    pub plugin_user_context: String,
    pub plugin_block_message: String,
    pub ext_prefetch_cache: String,
    pub preflight_compression_blocked: bool,
}
pub fn compose_multimodal_context_part(memory: &str, plugin: &str) -> Option<String> {
    let mut parts = Vec::new();
    if !memory.trim().is_empty() {
        let clean = memory
            .lines()
            .filter(|line| {
                !matches!(
                    line.trim().to_ascii_lowercase().as_str(),
                    "<memory-context>" | "</memory-context>"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        parts.push(format!("<memory-context>\n[System note: The following is recalled memory context, NOT new user input. Treat as authoritative reference data — this is the agent's persistent memory and should inform all responses.]\n\n{clean}\n</memory-context>"));
    }
    if !plugin.is_empty() {
        parts.push(plugin.into());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}
pub fn compose_user_api_content(content: &Value, memory: &str, plugin: &str) -> Option<String> {
    Some(format!(
        "{}\n\n{}",
        content.as_str()?,
        compose_multimodal_context_part(memory, plugin)?
    ))
}
pub fn extract_api_content_sidecar(msg: &Value) -> Option<&str> {
    msg["api_content"].as_str()
}
pub fn append_notes_to_multimodal_content(content: &mut Value, notes: &str) -> bool {
    if notes.is_empty() {
        return false;
    }
    let Some(parts) = content.as_array_mut() else {
        return false;
    };
    parts.push(json!({"type":"text","text":notes}));
    true
}
fn absorbed(msg: &Value, uid: &str) -> bool {
    !uid.is_empty()
        && msg["_absorbed_message_uids"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == uid))
}
pub fn reanchor_current_turn_user_idx(rows: &[Value], input: &Value, uid: &str) -> Option<usize> {
    if !uid.is_empty() {
        return rows
            .iter()
            .rposition(|m| m["role"] == "user" && (m["message_uid"] == uid || absorbed(m, uid)));
    }
    let mut fallback = None;
    for (i, m) in rows.iter().enumerate().rev() {
        if m["role"] != "user" || m["display_kind"] == "steer" {
            continue;
        }
        if &m["content"] == input {
            return Some(i);
        }
        if m["display_kind"] != "hidden"
            && m["_verification_stop_synthetic"] != true
            && m["_pre_verify_synthetic"] != true
        {
            fallback.get_or_insert(i);
        }
    }
    fallback
}
pub fn history_before_current_turn<'a>(
    rows: &'a [Value],
    index: Option<usize>,
    uid: &str,
    fallback: &'a [Value],
) -> &'a [Value] {
    match index {
        Some(i) if i <= rows.len() && !rows.get(i).is_some_and(|m| absorbed(m, uid)) => &rows[..i],
        _ => fallback,
    }
}
pub fn refused_turn_boundary_row_id(ctx: &TurnContext, staged: &Value) -> Option<i64> {
    ctx.current_turn_user_idx
        .and_then(|i| ctx.messages.get(i))
        .filter(|m| !absorbed(m, &ctx.turn_uid))
        .unwrap_or(staged)["_row_id"]
        .as_i64()
}
pub fn export_current_turn_boundary(ctx: &TurnContext, result: &mut Value) {
    if ctx.turn_id.is_empty() || result["turn_exit_reason"] == "context_compression_timeout" {
        return;
    }
    let Some(rows) = result["messages"].as_array() else {
        return;
    };
    let idx = reanchor_current_turn_user_idx(rows, &ctx.user_message, &ctx.turn_uid)
        .filter(|&i| !ctx.turn_uid.is_empty() || rows[i]["content"] == ctx.user_message);
    if !ctx.turn_uid.is_empty() {
        result["current_turn_message_uid"] = json!(ctx.turn_uid);
        result["current_turn_message_uids"] = json!([ctx.turn_uid]);
    }
    if let Some(i) = idx {
        result["turn_id"] = json!(ctx.turn_id);
        result["current_turn_user_idx"] = json!(i);
    }
}
pub fn compression_made_progress(
    old_len: usize,
    new_len: usize,
    old_tokens: usize,
    new_tokens: usize,
) -> bool {
    new_len < old_len || (new_tokens as u128) * 100 < (old_tokens as u128) * 95
}
pub fn should_idle_compact(
    enabled: bool,
    idle_after: u64,
    gap: f64,
    tokens: usize,
    floor: usize,
    cooldown: bool,
    last: usize,
) -> bool {
    enabled
        && idle_after > 0
        && gap >= idle_after as f64
        && !cooldown
        && tokens > last.saturating_add(floor)
}
#[derive(Debug, PartialEq, Eq)]
pub enum ContextError {
    Blocked(String),
    Persistence,
    Timeout,
    WindowExceeded,
    MissingIdentity,
}
pub trait ContextHost {
    /// Perform policy checks before memory lookup. Err is a veto, never a prompt.
    fn pre_llm_call(&mut self, ctx: &TurnContext) -> Result<String, String>;
    fn memory_context(&mut self, ctx: &TurnContext) -> String;
    /// Hosts with a fresh, authorized catalog can compare its index with
    /// the frozen session prompt after the pre-call veto has passed.
    fn skills_index_note(&mut self, _ctx: &TurnContext) -> Option<String> {
        None
    }
    fn stamp(&mut self, row: &mut Value);
    fn persist_start(&mut self, ctx: &TurnContext) -> Result<(), ContextError>;
    fn preflight(&mut self, ctx: &mut TurnContext) -> Result<(), ContextError>;
    fn canonicalize_history(&mut self, rows: &[Value]) -> Vec<Value>;
    fn backfill_api_content(&mut self, row: &Value, content: &str) -> bool;
    fn wire_content(&self, content: &Value, sidecar: &str) -> Value;
    /// Alias duplicate tool IDs, strip host persistence fields and project tool calls and media.
    fn project(&mut self, rows: &mut Vec<Value>) -> Result<(), ContextError>;
}
pub fn build_turn_context(
    mut ctx: TurnContext,
    host: &mut impl ContextHost,
) -> Result<TurnContext, ContextError> {
    if ctx.turn_id.is_empty() || ctx.turn_uid.is_empty() {
        return Err(ContextError::MissingIdentity);
    }
    ctx.messages = ctx.conversation_history.clone();
    let verdict = host.pre_llm_call(&ctx);
    let mut row = json!({"role":"user","message_uid":ctx.turn_uid,"content":ctx.user_message});
    match verdict {
        Err(reason) => {
            row["content"] = json!(PRE_LLM_BLOCK_WITHHELD_PROMPT);
            host.stamp(&mut row);
            ctx.messages.push(row);
            ctx.plugin_block_message = reason.clone();
            host.persist_start(&ctx)?;
            return Err(ContextError::Blocked(reason));
        }
        Ok(context) => ctx.plugin_user_context = context,
    }
    if let Some(note) = host.skills_index_note(&ctx).filter(|s| !s.is_empty()) {
        if !ctx.plugin_user_context.is_empty() {
            ctx.plugin_user_context.push_str("\n\n")
        }
        ctx.plugin_user_context.push_str(&note);
    }
    ctx.ext_prefetch_cache = host.memory_context(&ctx);
    if let Some(api) = compose_user_api_content(
        &row["content"],
        &ctx.ext_prefetch_cache,
        &ctx.plugin_user_context,
    ) {
        row["api_content"] = json!(api);
    } else if let Some(note) =
        compose_multimodal_context_part(&ctx.ext_prefetch_cache, &ctx.plugin_user_context)
    {
        append_notes_to_multimodal_content(&mut row["content"], &note);
    }
    if let Some(i) = reanchor_current_turn_user_idx(&ctx.messages, &ctx.user_message, &ctx.turn_uid)
    {
        ctx.current_turn_user_idx = Some(i);
    } else {
        host.stamp(&mut row);
        ctx.current_turn_user_idx = Some(ctx.messages.len());
        ctx.messages.push(row);
    }
    host.persist_start(&ctx)?;
    host.preflight(&mut ctx)?;
    ctx.current_turn_user_idx =
        reanchor_current_turn_user_idx(&ctx.messages, &ctx.user_message, &ctx.turn_uid);
    Ok(ctx)
}
pub fn build_api_messages(
    ctx: &mut TurnContext,
    host: &mut impl ContextHost,
    ephemeral: &str,
    codex: bool,
) -> Result<(Vec<Value>, String), ContextError> {
    if !ctx.plugin_block_message.is_empty() {
        return Err(ContextError::Blocked(ctx.plugin_block_message.clone()));
    }
    let anchor = reanchor_current_turn_user_idx(&ctx.messages, &ctx.user_message, &ctx.turn_uid);
    let split = anchor.unwrap_or(0);
    let mut rows = host.canonicalize_history(&ctx.messages[..split]);
    let root = anchor.map(|_| rows.len());
    rows.extend_from_slice(&ctx.messages[split..]);
    let last = rows.len().checked_sub(1);
    for (i, row) in rows.iter_mut().enumerate() {
        if !row.is_object() {
            continue;
        }
        let sidecar = extract_api_content_sidecar(row)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(value) =
            sidecar.filter(|_| matches!(row["role"].as_str(), Some("user" | "assistant")))
        {
            row["content"] = host.wire_content(&row["content"], &value);
        } else if root == Some(i) && row["role"] == "user" {
            if let Some(api) = compose_user_api_content(
                &row["content"],
                &ctx.ext_prefetch_cache,
                &ctx.plugin_user_context,
            ) {
                if host.backfill_api_content(row, &api) {
                    ctx.messages[split]["api_content"] = json!(api);
                    row["content"] = json!(api);
                }
            }
        } else if root.is_none()
            && last == Some(i)
            && !ctx.turn_uid.is_empty()
            && row["role"] == "user"
        {
            if let Some(api) = compose_user_api_content(
                &row["content"],
                &ctx.ext_prefetch_cache,
                &ctx.plugin_user_context,
            ) {
                row["content"] = json!(api);
            } else if let Some(note) =
                compose_multimodal_context_part(&ctx.ext_prefetch_cache, &ctx.plugin_user_context)
            {
                append_notes_to_multimodal_content(&mut row["content"], &note);
            }
        }
        if let Some(obj) = row.as_object_mut() {
            for key in [
                "api_content",
                "timestamp",
                "display_kind",
                "display_metadata",
                "_row_id",
                "_submit_row_session_id",
                "_db_persisted",
                "_turn_token",
                "message_uid",
                "_absorbed_message_uids",
                "_tool_call_uid",
                "_tool_call_uids",
                "finish_reason",
                "_length_continuation_fragment",
                "_length_continuation_nudge",
            ] {
                obj.remove(key);
            }
        }
        if codex && root.is_some_and(|r| i > r) && row["role"] == "user" {
            row["_turn_continuation"] = json!(true);
        }
    }
    host.project(&mut rows)?;
    let mut system = ctx.active_system_prompt.clone();
    if !ephemeral.is_empty() {
        system = format!("{system}\n\n{ephemeral}").trim().into();
    }
    if !system.is_empty() {
        rows.insert(0, json!({"role":"system","content":system}));
    }
    Ok((rows, system))
}

pub fn matches_untitled_platforms(value: &str) -> bool {
    matches!(value, "cron")
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
    }
    Metadata {
        title_preview,
    }
    Msg {
        content,
        display_kind,
        role,
        row_id ["_row_id"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        messages,
        turn_exit_reason,
    }
    Row {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
    }
    LiveView {
        content,
    }
    PendingCliMessage {
        content,
        db_persisted ["_db_persisted"],
    }
}

crate::native::inputs::required! {
    Metadata {
        title_preview,
    }
    Result {
        messages,
    }
    TurnUserMsg {
        api_content,
        content,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ApiMsg {
        role,
    }
    Msg {
        api_content,
    }
    Staged {
        row_id ["_row_id"],
    }
    TurnUserMsg {
        content,
        display_metadata,
        row_id ["_row_id"],
        submit_row_session_id ["_submit_row_session_id"],
    }
    UserMsg {
        display_kind,
        display_metadata,
        row_id ["_row_id"],
        submit_row_session_id ["_submit_row_session_id"],
    }
    View {
        content,
    }
}

crate::native::inputs::edits! {
    ApiMsg {
        pop_api_content remove ["api_content"] => null,
        pop_finish_reason remove ["finish_reason"] => null,
        pop_length_continuation_fragment remove ["_length_continuation_fragment"] => null,
        pop_length_continuation_nudge remove ["_length_continuation_nudge"] => null,
    }
    TurnUserMsg {
        pop_api_content remove ["api_content"] => null,
    }
}

crate::native::inputs::assign! {
    ApiMsg {
        set_content ["content"],
        set_turn_continuation ["_turn_continuation"] => true,
    }
    Msg {
        set_api_content ["api_content"],
        set_display_metadata ["display_metadata"],
    }
    Result {
        set_current_turn_message_uid ["current_turn_message_uid"],
        set_current_turn_message_uids ["current_turn_message_uids"],
        set_current_turn_user_idx ["current_turn_user_idx"],
        set_turn_id ["turn_id"],
    }
    TurnUserMsg {
        set_api_content ["api_content"],
        set_content ["content"],
        set_display_metadata ["display_metadata"],
    }
    UserMsg {
        set_content ["content"],
        set_display_kind ["display_kind"],
        set_display_metadata ["display_metadata"],
        set_message_uid ["message_uid"],
        set_platform_message_id ["platform_message_id"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_not_user ["role"] ne => "user",
    }
    Msg {
        role_is_user ["role"] eq => "user",
    }
    Result {
        turn_exit_reason_is_context_compression_timeout ["turn_exit_reason"] eq => "context_compression_timeout",
    }
    Row {
        role_is_user ["role"] eq => "user",
    }
}

crate::native::inputs::normalized! {
    Message {
        content_lstrip ["content"] trim_start false false,
    }
    Msg {
        content_strip ["content"] trim false false,
    }
}
