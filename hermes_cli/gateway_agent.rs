//! Session-scoped gateway turns. Construction and event processing never submit a prompt.
use super::gateway_cli_commands::Connection;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Authorization covers the exact operation, arguments, session and connection epoch.
/// Implementations must reject credential forwarding and unauthorized inference.
pub trait Authorized: Connection {
    fn permits(&self, method: &str, args: &Value) -> bool;
    fn epoch(&self) -> u64;
}

pub(super) fn rpc(c: &mut impl Authorized, method: &str, args: Value) -> Result<Value, String> {
    if !c.permits(method, &args) {
        return Err("gateway operation denied".into());
    }
    let epoch = c.epoch();
    let reply = c.call(method, args).map_err(|e| e.message)?;
    if epoch != c.epoch() {
        return Err("gateway connection replaced".into());
    }
    Ok(reply)
}

pub fn stats_from_snapshot_usage(usage: &Value) -> Option<Value> {
    let used = usage["context_used"].as_u64()?;
    let mut v = json!({"last_prompt_tokens":used,"context_tokens":used,
        "context_length":usage["context_max"].as_u64().unwrap_or_default(),
        "context_source":usage["context_source"].as_str().filter(|s| !s.is_empty()).unwrap_or("provider_usage")});
    if let Some(n) = usage["compressions"].as_u64() {
        v["compression_count"] = json!(n);
    }
    Some(v)
}

pub fn review_summary_line(payload: &Value) -> Option<String> {
    let text = payload["text"].as_str()?.trim();
    (!text.is_empty()).then(|| format!("  {text}"))
}

#[derive(Default)]
pub struct GatewayAgent {
    session: String,
    admission: Option<String>,
    submission: Option<String>,
    generation: Option<u64>,
    segment: String,
    seen: BTreeSet<String>,
    gapped: bool,
    pub stats: Option<Value>,
    pub result: Option<Value>,
}

impl GatewayAgent {
    pub fn new(session: &str) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }

    pub fn submit(
        &mut self,
        c: &mut impl Authorized,
        id: &str,
        message: &str,
        persisted: Option<&str>,
    ) -> Result<Value, String> {
        if self.session.trim().is_empty()
            || id.trim().is_empty()
            || self.submission.is_some()
            || self.admission.is_some()
        {
            return Err("missing session or unresolved turn".into());
        }
        let text = persisted.unwrap_or(message);
        let mut args = json!({"session_id":self.session,"submission_id":id,"text":text});
        if text != message {
            args["api_text"] = json!(message);
        }
        if !c.permits("prompt.submit", &args) {
            return Err("prompt denied".into());
        }
        self.submission = Some(id.into());
        let receipt = rpc(c, "prompt.submit", args)?;
        self.adopt(&receipt)?;
        Ok(receipt)
    }

    /// An uncertain submission must be reconciled with its original id, never resubmitted.
    pub fn adopt(&mut self, receipt: &Value) -> Result<(), String> {
        let id = receipt["admission_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing admission")?;
        if self.session.is_empty()
            || self.admission.is_some()
            || receipt["session_id"]
                .as_str()
                .is_some_and(|s| s != self.session)
            || receipt["submission_id"]
                .as_str()
                .is_some_and(|s| self.submission.as_deref() != Some(s))
        {
            return Err("turn identity mismatch".into());
        }
        self.admission = Some(id.into());
        self.generation = receipt["execution_generation"].as_u64();
        self.gapped = false;
        self.seen.clear();
        self.segment.clear();
        self.result = None;
        if receipt["status"] == "terminal" {
            self.finish(receipt);
        }
        Ok(())
    }

    pub fn replay_gap(&mut self) {
        self.gapped = true;
    }

    fn finish(&mut self, receipt: &Value) {
        if let Some(s) = stats_from_snapshot_usage(&receipt["usage"]) {
            self.stats = Some(s);
        }
        self.result = Some(receipt.clone());
        self.admission = None;
        self.generation = None;
        self.submission = None;
    }

    pub fn recover(&mut self, c: &mut impl Authorized) -> Result<Value, String> {
        let id = self.admission.as_deref().ok_or("no admitted turn")?;
        let r = rpc(
            c,
            "prompt.receipt",
            json!({"session_id":self.session,"admission_id":id,"include_result":true}),
        )?;
        if r["admission_id"].as_str().is_some_and(|a| a != id)
            || r["session_id"].as_str().is_some_and(|s| s != self.session)
            || self
                .generation
                .zip(r["execution_generation"].as_u64())
                .is_some_and(|(a, b)| a != b)
        {
            return Err("receipt mismatch".into());
        }
        if r["status"] == "terminal" {
            self.finish(&r);
        } else if self.generation.is_none() {
            self.generation = r["execution_generation"].as_u64();
        }
        Ok(r)
    }

    pub fn control(
        &self,
        c: &mut impl Authorized,
        verb: &str,
        text: &str,
    ) -> Result<Value, String> {
        let generation = self.generation.ok_or("execution not ready")?;
        let method = match verb {
            "interrupt" => "session.interrupt",
            "redirect" => "session.redirect",
            "steer" => "session.steer",
            _ => return Err("unsupported control".into()),
        };
        let mut args = json!({"session_id":self.session,"execution_generation":generation});
        if verb != "interrupt" {
            args["text"] = json!(text);
        }
        rpc(c, method, args)
    }

    pub fn event(&mut self, frame: &Value) -> Option<Value> {
        let kind = frame["type"].as_str()?;
        let p = &frame["payload"];
        let id = frame["admission_id"]
            .as_str()
            .or_else(|| p["admission_id"].as_str())?;
        if frame["session_id"] != self.session || self.admission.as_deref() != Some(id) {
            return None;
        }
        if let Some(g) = frame["execution_generation"].as_u64() {
            if self.generation.is_some_and(|old| old != g) {
                return None;
            }
            self.generation = Some(g);
        }
        match kind {
            "message.delta" if self.gapped => return None,
            "message.delta" => match p["text"].as_str() {
                Some(text) => self.segment.push_str(text),
                None => self.segment.clear(),
            },
            "message.interim" | "message.complete" => {
                let text = p["text"].as_str().unwrap_or_default().trim();
                let shown = text.is_empty()
                    || text == self.segment.trim()
                    || !self.seen.insert(text.into());
                if !text.is_empty() {
                    self.seen.insert(text.into());
                }
                self.segment.clear();
                if kind == "message.complete" {
                    self.finish(p);
                }
                if shown {
                    return None;
                }
            }
            "review.summary" | "plugin.card" => return review_summary_line(p).map(Value::String),
            "message.start"
            | "tool.generating"
            | "tool.progress"
            | "tool.start"
            | "tool.complete"
            | "todo.updated"
            | "session.control.update"
            | "notification.show"
            | "notification.clear"
            | "reaction"
            | "agent.print"
            | "approval.request"
            | "clarify.request" => {}
            _ => return None,
        }
        Some(frame.clone())
    }
}

crate::hermes_cli::config::readers! {
    Config {
        enabled,
        effort,
    }
}

crate::native::failure::named! {
    ClipRefused: ["ValueError", "Exception"],
}

pub fn lookup_counter_from_usage(key: &str) -> Option<&'static str> {
    match key {
        "session_input_tokens" => Some("input_tokens"),
        "session_output_tokens" => Some("output_tokens"),
        "session_prompt_tokens" => Some("prompt_tokens"),
        "session_completion_tokens" => Some("completion_tokens"),
        "session_total_tokens" => Some("total_tokens"),
        "session_cache_read_tokens" => Some("cache_read_tokens"),
        "session_cache_write_tokens" => Some("cache_write_tokens"),
        "session_reasoning_tokens" => Some("reasoning_tokens"),
        "session_api_calls" => Some("api_calls"),
        _ => None,
    }
}

pub fn matches_undelivered_correction_reasons(value: &str) -> bool {
    matches!(
        value,
        "execution_not_ready" | "stale_generation" | "unsupported_control"
    )
}

crate::native::patterns::compiled!(
    CLIP_HINT_PATTERN,
    r#"\A(?:^\[(Audio|Video) attached at: (.+?)(?: \| [^\]\n]*)?\]$)"#
);

crate::native::inputs::fields! {
    Params {
        admission_id,
        backend || "",
        display_name || "",
        env_var || "",
        execution_generation,
        finite,
        hint || "",
        metadata,
        origin || "",
        payload || {},
        prompt || "",
        questions,
        session_id,
        site || "",
        type_field ["type"],
    }
    Payload {
        admission_id,
        already_streamed,
        args,
        choices || [],
        command || "",
        count,
        description || "",
        duration_s,
        id,
        index,
        inline_diff,
        is_error,
        jobs,
        label,
        level || "info",
        message,
        multi_select,
        name,
        optional,
        percent,
        preview,
        profile,
        progress,
        provider || "",
        question || "",
        result,
        scope,
        status || "",
        tool_call_id || "",
        tool_id,
        tool_name || "tool",
        total,
        ttl_ms,
        why,
    }
    Usage {
        avg_latency_s,
        completion_tokens,
        compression_count,
        compressions,
        config_context_length,
        context_length,
        context_max || 0,
        context_tokens,
        context_used,
        input_tokens,
        last_prompt_tokens,
        model,
        output_tokens,
        prompt_tokens,
        provider,
        rate_limit,
        tokens_per_s,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        captured_at || 0.0,
        provider || "",
    }
    Info {
        context_length,
        model,
        provider,
        reasoning_effort,
    }
    Part {
        text || "",
        type_field ["type"],
    }
    Reply {
        answers || {},
        outcome,
    }
    Resp {
        providers,
    }
    Result {
        delivered,
        execution_generation,
        model,
        provider,
        status,
        summary,
    }
    Row {
        execution_generation,
        status,
    }
    Snapshot {
        pending,
        pending_connection,
        prompts || [],
        revision,
        todos,
    }
}

pub const INTERRUPT_SETTLE_SECONDS: f64 = 10.0;
pub const POLL: f64 = 0.1;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        identifier || "",
    }
    Frame {
        method,
    }
    Receipt {
        execution_generation,
        outcome,
        result || {},
        steer_evidence,
        usage || {},
    }
    Stats {
        api_calls,
        usage,
    }
    TurnRoute {
        provider,
    }
}

crate::native::inputs::required! {
    Complete {
        warning,
    }
    Frame {
        id,
        method,
    }
    Info {
        context_length,
        model,
        provider,
    }
    Job {
        index_field ["index"],
    }
    Out {
        final_response,
        messages,
        response_previewed,
    }
    Params {
        execution_generation,
        submission_id,
    }
    Payload {
        count,
        index_field ["index"],
        jobs,
        why,
    }
    Receipt {
        execution_generation,
    }
    Reply {
        outcome,
    }
    Result {
        confirm,
        summary,
    }
    Row {
        status,
    }
    Snapshot {
        execution_generation,
        revision,
        todos,
    }
    Staged {
        display_kind,
        mime,
        path,
    }
    Stored {
        api_calls,
    }
    Tool {
        function,
    }
    Usage {
        completion_tokens,
        compression_count,
        compressions,
        context_length,
        context_tokens,
        context_used,
        last_prompt_tokens,
        model,
        prompt_tokens,
        provider,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Choices {
        always ["always"],
        session ["session"],
    }
    Frame {
        id ["id"],
    }
    Stored {
        final_response ["final_response"],
    }
    Usage {
        config_context_length ["config_context_length"],
        rate_limit ["rate_limit"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Out {
        response_previewed_or_response_reused ["response_previewed", "response_reused"],
    }
    Payload {
        label_or_name ["label", "name"],
        name_or_tool_name ["name", "tool_name"],
        text_or_preview ["text", "preview"],
        tool_id_or_tool_call_id ["tool_id", "tool_call_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Adopted {
        recovered,
    }
    After {
        messages || [],
    }
    Complete {
        response_reused,
    }
    Config {
        effort,
        enabled,
    }
    Out {
        failed,
        final_response,
        interrupted,
        pre_transform_response,
        response_previewed,
        response_reused,
        response_transformed,
    }
    Payload {
        index_field ["index"],
        key,
    }
    Prompt {
        execution_generation,
        kind,
        prompt_id,
    }
    Staged {
        display_kind,
    }
    Stored {
        api_calls,
        compressed ["_compressed"],
        messages,
    }
    Usage {
        context_source,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_jobs ["jobs"],
        set_moa_count ["moa_count"],
        set_moa_index ["moa_index"],
        set_optional ["optional"] => true,
        set_settled ["settled"],
        set_why ["why"],
    }
    Info {
        set_reasoning_effort ["reasoning_effort"],
    }
    Out {
        set_completed ["completed"] => false,
        set_final_response ["final_response"],
        set_interrupted ["interrupted"] => true,
        set_messages ["messages"],
        set_outcome ["outcome"],
        set_response_previewed ["response_previewed"],
        set_session_id ["session_id"],
        set_shown_before_card ["shown_before_card"],
        set_steer_notice ["steer_notice"],
        set_storage_warning ["storage_warning"],
    }
    Params {
        set_api_text ["api_text"],
        set_attachments ["attachments"],
        set_clarify_batch ["clarify_batch"] => true,
        set_display_kind ["display_kind"],
        set_finite ["finite"] => true,
        set_model_override ["model_override"],
        set_observe_computer ["observe_computer"],
        set_surface ["surface"],
    }
    Payload {
        set_focus ["focus"],
        set_keep_last ["keep_last"],
        set_partial ["partial"] => true,
    }
    Stats {
        set_compression_count ["compression_count"],
    }
    Usage {
        set_api_calls ["api_calls"],
    }
}

crate::native::inputs::checks! {
    Adopted {
        has_recovered ["recovered"] truthy,
    }
    Config {
        enabled_is_false ["enabled"] eq => false,
    }
    Info {
        has_context_length ["context_length"] truthy,
        has_model ["model"] truthy,
        has_provider ["provider"] truthy,
    }
    Out {
        has_failed ["failed"] truthy,
    }
    Params {
        execution_generation_is_not_null ["execution_generation"] ne => null,
    }
    Part {
        type_is_image_url ["type"] eq => "image_url",
        type_is_text ["type"] eq => "text",
    }
    Payload {
        count_is_not_null ["count"] ne => null,
        has_already_streamed ["already_streamed"] truthy,
        has_is_error ["is_error"] truthy,
        has_jobs ["jobs"] truthy,
        has_optional ["optional"] truthy,
        has_why ["why"] truthy,
        index_is_not_null ["index"] ne => null,
    }
    Receipt {
        execution_generation_is_not_null ["execution_generation"] ne => null,
    }
    Result {
        delivered_is_false ["delivered"] eq => false,
        status_is_confirmation_required ["status"] eq => "confirmation_required",
        status_is_noop ["status"] eq => "noop",
    }
    Row {
        status_is_not_queued ["status"] ne => "queued",
        status_is_started ["status"] eq => "started",
        status_is_unknown ["status"] eq => "unknown",
    }
    Usage {
        has_context_length ["context_length"] truthy,
        has_model ["model"] truthy,
        has_provider ["provider"] truthy,
    }
}

crate::native::inputs::normalized! {
    Payload {
        provider_strip_lower ["provider"] trim_lower true true => "",
        status_strip_lower ["status"] trim_lower true true => "",
        text_strip ["text"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_generation_and_repeated_text() {
        let mut agent = GatewayAgent::new("s");
        agent
            .adopt(&json!({"admission_id":"a","execution_generation":3}))
            .unwrap();
        let mut f = json!({"session_id":"s","admission_id":"a","execution_generation":2,
            "type":"message.delta","payload":{"text":"hi"}});
        assert!(agent.event(&f).is_none());
        f["execution_generation"] = json!(3);
        assert!(agent.event(&f).is_some());
        f["type"] = json!("message.complete");
        assert!(agent.event(&f).is_none());
        assert!(agent.result.is_some());
    }
}
