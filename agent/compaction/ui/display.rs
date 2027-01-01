//! Compaction UI and local event projections.
use serde_json::{json, Value};
use std::path::Path;

pub const SCHEMA_NAME: &str = "amateras.compaction";
pub const SCHEMA_VERSION: &str = "1";
pub const COMPACTION_MARK: &str = "compaction";
pub const ATTEMPT_MARK: &str = "compaction.attempt";
const SKIP: &[&str] = &[
    "attempt_superseded",
    "empty_post_handoff_window",
    "explicit_interrupt",
    "insufficient_messages",
    "lock_contended",
    "no_compressible_window",
    "snapshot_stale",
];
const FAIL: &[&str] = &[
    "aux_model_fallback",
    "commit_fence_cancelled",
    "empty_transcript",
    "exception",
    "feasibility_skip",
    "no_progress",
    "none",
    "other",
    "pool_saturated",
    "rollback",
    "session_split_failed",
    "stall_deterministic_fallback",
    "stall_interrupted",
    "summary_auth_failure",
    "summary_empty_content_failure",
    "summary_generation_aborted",
    "summary_generation_failed",
    "summary_network_failure",
    "summary_overload_degraded",
    "summary_overload_failure",
    "summary_truncated_failure",
    "unknown",
    "would_grow",
    "blocked:cooldown",
    "blocked:structural_backoff",
    "blocked:ineffective",
    "blocked:unknown",
    "codex_auto_native",
    "codex_auto_off",
    "codex_no_thread",
    "codex_compaction_failed",
    "session_ownership_lost",
    "session_ownership_unreadable",
    "cooldown_state_unreadable",
    "empty_transcript",
    "summary_model_benched",
    "summary_server_failure",
];
const FIELDS: &[&str] = &[
    "harness",
    "kind",
    "scope",
    "official",
    "method",
    "trigger",
    "trigger_class",
    "overflow_reason",
    "outcome",
    "failure_class",
    "attempt_id",
    "session_id",
    "tokens_before",
    "tokens_after",
    "tokens_reclaimed",
    "token_count_method",
    "messages_before",
    "messages_after",
    "items_dropped",
    "context_limit",
    "threshold_tokens",
    "protected_head_tokens",
    "middle_window_tokens",
    "protected_tail_tokens",
    "duration_ms",
    "summary_generation_ms",
    "aux_call_duration_ms",
    "queue_wait_ms",
    "commit_ms",
    "summarizer_provider",
    "summarizer_model",
    "tool_results_pruned",
    "reasoning_items_pruned",
    "summary_input_omitted_chars",
    "compression_count",
    "in_place",
    "session_rotated",
    "split_status",
    "cache_break",
    "has_focus_topic",
];
const INTS: &[(&str, &str)] = &[
    ("tokens_before", "tokens_before"),
    ("tokens_after", "tokens_after"),
    ("tokens_reclaimed", "tokens_reclaimed"),
    ("messages_before", "messages_before"),
    ("messages_after", "messages_after"),
    ("items_dropped", "items_dropped"),
    ("main_context_limit", "context_limit"),
    ("effective_threshold", "threshold_tokens"),
    ("protected_head_tokens", "protected_head_tokens"),
    ("middle_window_tokens", "middle_window_tokens"),
    ("protected_tail_tokens", "protected_tail_tokens"),
    ("total_duration_ms", "duration_ms"),
    ("summary_generation_ms", "summary_generation_ms"),
    ("aux_call_duration_ms", "aux_call_duration_ms"),
    ("queue_wait_ms", "queue_wait_ms"),
    ("commit_ms", "commit_ms"),
    ("tool_results_pruned", "tool_results_pruned"),
    ("reasoning_items_pruned", "reasoning_items_pruned"),
    ("summary_input_omitted_chars", "summary_input_omitted_chars"),
];
const TRIGGERS: &[&str] = &[
    "manual",
    "turn_start_threshold",
    "pre_api",
    "post_tool",
    "idle",
    "engine_preflight",
    "overflow",
    "gateway_hygiene",
    "cache_expiry",
    "between_turns",
    "proactive_prune",
    "provider",
    "unknown",
];

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn closed<'a>(v: &'a Value, vocabulary: &[&str], default: &'a str) -> &'a str {
    match string(v) {
        "" => default,
        s if vocabulary.contains(&s) => s,
        _ => "other",
    }
}
pub fn failure_class(s: &str) -> &str {
    if s.starts_with("exception:") {
        "exception"
    } else if s.starts_with("rollback:") {
        "rollback"
    } else if s.is_empty() {
        "none"
    } else if SKIP.contains(&s) || FAIL.contains(&s) {
        s
    } else {
        "other"
    }
}
pub fn event_name(p: &Value) -> &'static str {
    if p["outcome"] == "committed" && matches!(string(&p["scope"]), "history" | "provider") {
        COMPACTION_MARK
    } else {
        ATTEMPT_MARK
    }
}
fn payload(mut p: Value) -> Value {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for &key in FIELDS {
        if p.get(key).is_none() {
            p[key] = Value::Null;
        }
    }
    p["harness"] = json!("amateras");
    if string(&p["attempt_id"]).is_empty() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        p["attempt_id"] = json!(format!(
            "{:016x}{:08x}{:08x}",
            now.as_nanos() as u64,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed) as u32
        ));
    }
    if p["scope"] == "history" {
        p["cache_break"] = json!(p["outcome"] == "committed");
    }
    p
}
pub fn attempt_payload(r: &Value, compression_count: Option<u64>) -> Value {
    let native = r["route"] == "codex_app_server";
    let failure = failure_class(string(&r["failure_class"]));
    let outcome = if r["history_rewritten"] == true {
        "committed"
    } else {
        match string(&r["commit_status"]) {
            "aborted" if SKIP.contains(&failure) => "skipped",
            "aborted"
                if matches!(
                    failure,
                    "would_grow" | "no_progress" | "commit_fence_cancelled"
                ) =>
            {
                "aborted"
            }
            "aborted" => "failed",
            o @ ("skipped" | "committed" | "failed" | "blocked") => o,
            _ => "other",
        }
    };
    let (trigger, class) = if r["trigger_source"] == "auto" {
        ("unknown", "auto")
    } else {
        let t = closed(&r["trigger_source"], TRIGGERS, "unknown");
        (
            t,
            match t {
                "manual" | "provider" | "overflow" => t,
                "unknown" | "other" => "unknown",
                _ => "auto",
            },
        )
    };
    let mut p = json!({
        "kind": if native { "provider_native" } else { "summarize" },
        "scope": if native { "provider" } else { "history" }, "official": true,
        "method": closed(&r["method"], &["llm_summary","aux_fallback_main","deterministic_fallback","deterministic_prune","provider","none"], "none"),
        "trigger":trigger,"trigger_class":class,"outcome":outcome,"failure_class":failure,
        "attempt_id":string(&r["attempt_id"]), "session_id":string(&r["session_id"]),
        "compression_count":compression_count,"has_focus_topic":r["has_focus_topic"].as_bool()
    });
    for &(src, dst) in INTS {
        p[dst] = json!(r[src].as_i64());
    }
    for (k, vocab) in [
        (
            "split_status",
            &[
                "not_applicable",
                "in_place_committed",
                "rotated_committed",
                "failed_not_indexed",
                "aborted",
            ][..],
        ),
        (
            "overflow_reason",
            &["context_overflow", "long_context_tier", "payload_too_large"][..],
        ),
        ("token_count_method", &["estimate_rough"][..]),
    ] {
        let v = closed(&r[k], vocab, "");
        if !v.is_empty() {
            p[k] = json!(v);
        }
    }
    for (k, d) in [
        ("aux_provider", "summarizer_provider"),
        ("aux_model", "summarizer_model"),
    ] {
        if !string(&r[k]).is_empty() {
            p[d] = r[k].clone();
        }
    }
    if matches!(
        string(&p["split_status"]),
        "in_place_committed" | "rotated_committed"
    ) {
        p["in_place"] = json!(p["split_status"] == "in_place_committed");
        p["session_rotated"] = json!(p["split_status"] == "rotated_committed");
    }
    payload(p)
}
pub fn prune_payload(sid: &str, before: i64, after: i64, messages: usize, pruned: usize) -> Value {
    payload(
        json!({"session_id":sid,"kind":"prune_tool_results","scope":"history","official":false,
        "trigger":"proactive_prune","trigger_class":"auto","outcome":"committed","method":"deterministic_prune",
        "failure_class":"none","tokens_before":before,"tokens_after":after,"tokens_reclaimed":before.saturating_sub(after),
        "token_count_method":"estimate_rough","messages_before":messages,"messages_after":messages,"tool_results_pruned":pruned}),
    )
}
pub fn provider_native_payload(sid: &str, compression_count: Option<u64>) -> Value {
    payload(
        json!({"session_id":sid,"kind":"provider_native","scope":"provider","official":false,
        "trigger":"provider","trigger_class":"provider","outcome":"committed","method":"provider",
        "failure_class":"none","compression_count":compression_count}),
    )
}
pub fn fire_post_compaction(
    p: &Value,
    live: &str,
    persist_disabled: bool,
    hook: impl FnOnce(&Value),
) {
    if persist_disabled || event_name(p) != COMPACTION_MARK {
        return;
    }
    let old = string(&p["session_id"]);
    let id = if live.is_empty() { old } else { live };
    let removed = p["messages_before"]
        .as_i64()
        .zip(p["messages_after"].as_i64())
        .map(|(b, a)| b.saturating_sub(a));
    hook(
        &json!({"session_id":id,"old_session_id":if old == id { "" } else { old },"kind":p["kind"],
        "reason":p["trigger"],"before_tokens":p["tokens_before"],"after_tokens":p["tokens_after"],"messages_removed":removed}),
    );
}

pub(crate) fn commas(n: u64) -> String {
    let raw = n.to_string();
    let mut out = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i != 0 && (raw.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Unchanged,
    CommitFailed,
    Committed,
}
#[derive(Debug, Default, Clone)]
pub struct CompressionOutcome {
    pub status: Status,
    pub fallback_used: bool,
    pub dropped_count: Option<u64>,
    pub failure_reason: Option<String>,
    pub saved_not_adopted: bool,
}
impl CompressionOutcome {
    pub fn committed(state: &Value) -> Self {
        Self {
            status: Status::Committed,
            fallback_used: state["_last_summary_fallback_used"] == true
                && state["_last_feasibility_skip"] != true,
            dropped_count: state["_last_summary_dropped_count"].as_u64(),
            failure_reason: state["_last_summary_error"].as_str().map(str::to_owned),
            saved_not_adopted: false,
        }
    }
}
pub const DATA_POLICY_COMPRESSION_NOTE: &str = "The compression model may train on your data, and this chat holds a connected-app result, so nothing was summarized. Set a no-training model for compression (auxiliary.compression.model), or start a new chat with /new.";
pub fn summary_blocked_by_data_policy(reason: &str) -> bool {
    reason.contains("data_policy_denied")
}
pub fn describe_compression_lock_skip(holder: Option<&str>) -> String {
    match holder.filter(|h| !h.trim().is_empty()) {
        Some(h) => format!("⏳ Compression already in progress for this session (holder: {h}). Please wait for it to finish."),
        None => "⏳ Compression skipped: could not acquire this session's compression lock. Another compression may still be running, or the lock check failed — try again shortly.".into()
    }
}
pub fn compression_aborted_warning(redacted_error: &str) -> String {
    if summary_blocked_by_data_policy(redacted_error) {
        format!("⚠ Compression skipped. {DATA_POLICY_COMPRESSION_NOTE} No messages were dropped.")
    } else {
        let reason = if redacted_error.is_empty() {
            "unknown error"
        } else {
            redacted_error
        };
        format!("⚠ Compression aborted: {reason}. No messages were dropped — conversation continues unchanged. Run /compress to retry, or /new to start a fresh session.")
    }
}
pub fn summarize_manual_compression(
    before: &[Value],
    after: &[Value],
    before_tokens: u64,
    after_tokens: u64,
    state: &Value,
    outcome: Option<&CompressionOutcome>,
    redact: impl FnOnce(&str) -> String,
) -> Value {
    let saved = outcome.is_some_and(|o| o.saved_not_adopted);
    let status = outcome.map(|o| o.status);
    let failed = status == Some(Status::CommitFailed);
    let (before, bt) = if matches!(status, Some(Status::Unchanged | Status::CommitFailed)) {
        (after, after_tokens)
    } else {
        (before, before_tokens)
    };
    let (b, a) = (before.len(), after.len());
    let noop = !saved && before == after;
    let aborted = failed || state["_last_compress_aborted"] == true;
    let grow = state["_last_compress_refused_would_grow"] == true;
    let mut reason = string(&state["_last_summary_error"]).trim();
    let mut fallback = state["_last_summary_fallback_used"] == true;
    let mut dropped = state["_last_summary_dropped_count"].as_u64();
    if let Some(o) = outcome {
        fallback = o.status == Status::Committed && o.fallback_used;
        if failed {
            reason = "";
        }
        if o.status == Status::Committed {
            dropped = o.dropped_count;
            reason = o.failure_reason.as_deref().unwrap_or("").trim();
        }
    }
    let blocked = aborted && summary_blocked_by_data_policy(reason);
    let mut note = String::new();
    let headline = if failed {
        note = "The compressed history could not be saved.".into();
        "Compression failed: no messages were removed".into()
    } else if grow {
        note = "The generated summary was larger than what it would replace; no messages were removed.".into();
        format!("Compression refused (summary would grow the conversation): {b} messages preserved")
    } else if blocked {
        note = DATA_POLICY_COMPRESSION_NOTE.into();
        reason = "";
        format!("Compression skipped: {b} messages preserved")
    } else if aborted {
        note = "Summary generation failed; no messages were removed.".into();
        format!("Compression aborted: {b} messages preserved")
    } else if saved {
        if fallback {
            note.push_str("Summary generation failed; Amateras saved limited fallback context. ");
        }
        note.push_str(&format!(
            "This chat changed during compression, so the open session kept its {a} messages."
        ));
        "Compressed and saved".into()
    } else if fallback {
        note = format!("Summary generation failed; Amateras used limited fallback context and removed {} message(s).",dropped.unwrap_or(b.saturating_sub(a) as u64));
        format!("Compressed with fallback: {b} → {a} messages")
    } else if noop {
        format!("No changes from compression: {b} messages")
    } else {
        if a < b && after_tokens > bt {
            note = "Note: fewer messages can still raise this estimate when compression rewrites the transcript into denser summaries.".into();
        }
        format!("Compressed: {b} → {a} messages")
    };
    let token_line = if saved || (noop && bt == after_tokens) || grow {
        format!(
            "Approx request size: ~{} tokens (unchanged)",
            commas(if saved { after_tokens } else { bt })
        )
    } else {
        format!(
            "Approx request size: ~{} → ~{} tokens",
            commas(bt),
            commas(after_tokens)
        )
    };
    if !reason.is_empty() && (aborted || fallback) {
        note.push_str(&format!(" Reason: {}", redact(reason)));
    }
    json!({"noop":noop,"aborted":aborted,"blocked_by_data_policy":blocked,"refused_would_grow":grow,
        "fallback_used":fallback,"headline":headline,"token_line":token_line,"note":(!note.is_empty()).then_some(note)})
}

pub fn display_prompt_tokens(c: &Value) -> u64 {
    if c["awaiting_real_usage_after_compression"] == true {
        0
    } else {
        count(&c["last_prompt_tokens"])
    }
}
pub fn context_display_source(c: &Value) -> &'static str {
    let shown = count(&c["last_prompt_tokens"]);
    if shown > 0
        && c["last_real_prompt_tokens"]
            .as_f64()
            .is_some_and(|n| n != shown as f64)
    {
        "local_estimate"
    } else {
        "provider_usage"
    }
}
fn reading(used: u64, max: u64, source: &str) -> Value {
    let used = if max > 0 { used.min(max) } else { used };
    let pct = if max > 0 {
        (used as f64 / max as f64 * 100.).round_ties_even() as u64
    } else {
        0
    };
    json!({"context_used":used,"context_max":max,"context_percent":pct,"context_source":source,"context_estimated":source!="provider_usage"})
}
pub fn context_usage_fields(c: &Value) -> Value {
    let (used, max) = (display_prompt_tokens(c), count(&c["context_length"]));
    if used == 0 || max == 0 {
        json!({})
    } else {
        reading(used, max, context_display_source(c))
    }
}

const CATEGORIES: [(&str, &str, &str, &str); 8] = [
    ("system_prompt", "system", "■", "System prompt"),
    ("tool_definitions", "tools", "▣", "Tool definitions"),
    ("rules", "rules", "▩", "Rules"),
    ("skills", "skills", "▤", "Skills"),
    ("mcp", "mcp", "▥", "MCP"),
    ("subagent_definitions", "subagents", "▦", "Subagents"),
    ("memory", "memory", "▧", "Memory"),
    ("conversation", "conversation", "▨", "Conversation"),
];
fn glyph(c: &Value) -> &'static str {
    CATEGORIES
        .iter()
        .find(|v| v.0 == string(&c["id"]))
        .map_or("▪", |v| v.2)
}
fn skills_block(stable: &str) -> &str {
    let Some(at) = stable.find("<available_skills>") else {
        return "";
    };
    let block = &stable[at..];
    let end = "</available_skills>";
    block.find(end).map_or("", |i| &block[..i + end.len()])
}
pub fn stored_context_breakdown(prompt: &str, tools: &[Value], message_tokens: u64) -> Value {
    categories(&json!({"stable":prompt}), tools, message_tokens)
}
fn categories(parts: &Value, tools: &[Value], message_tokens: u64) -> Value {
    let stable = string(&parts["stable"]);
    let skills = skills_block(stable);
    let memory = string(&parts["memory"]);
    let user = string(&parts["user"]);
    let volatile = string(&parts["volatile"])
        .replace(memory, "")
        .replace(user, "");
    let prompt = format!(
        "{}\n\n{}",
        stable.replace(skills, "").trim(),
        volatile.trim()
    );
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    for tool in tools {
        let name = tool["function"]["name"]
            .as_str()
            .unwrap_or_else(|| string(&tool["name"]));
        groups[if name.starts_with("mcp_") {
            1
        } else if name == "delegate_task" {
            2
        } else {
            0
        }]
        .push(tool);
    }
    let estimate = |s: &str| (s.chars().count() as u64).div_ceil(4);
    let schema = groups.map(|g| {
        if g.is_empty() {
            0
        } else {
            estimate(&json!(g).to_string())
        }
    });
    let tokens = [
        estimate(prompt.trim()),
        schema[0],
        estimate(string(&parts["context"])),
        estimate(skills),
        schema[1],
        schema[2],
        estimate(format!("{memory}\n\n{user}").trim()),
        message_tokens,
    ];
    let mut rows = Vec::new();
    for ((id, color, _, label), n) in CATEGORIES.into_iter().zip(tokens) {
        if n > 0 || id == "conversation" {
            rows.push(json!({"id":id,"color":format!("var(--context-usage-{color})"),"label":label,"tokens":n}));
        }
    }
    json!({"categories":rows,"estimated_total":tokens.into_iter().fold(0u64,u64::saturating_add)})
}
pub fn live_context_breakdown(
    agent: &Value,
    message_tokens: u64,
    anchor: Option<(u64, &str)>,
) -> Value {
    let mut data = categories(&agent["parts"], array(&agent["tools"]), message_tokens);
    let c = &agent["context_compressor"];
    let (used, source) = anchor.unwrap_or_else(|| match display_prompt_tokens(c) {
        0 => (count(&data["estimated_total"]), "local_estimate"),
        n => (n, context_display_source(c)),
    });
    if let (Some(obj), Value::Object(fields)) = (
        data.as_object_mut(),
        reading(used, count(&c["context_length"]), source),
    ) {
        obj.extend(fields);
    }
    data["model"] = json!(string(&agent["model"]));
    for k in ["prompt_cache", "prompt_cache_miss"] {
        data[k] = agent[k].clone();
    }
    data
}
pub fn compute_context_details(skills: &[Value], toolsets: &[Value]) -> Value {
    let tokens = |v: &Value| count(v).div_ceil(4);
    let skills = skills
        .iter()
        .map(|s| {
            json!({"name":string(&s["name"]),"index_tokens":tokens(&s["index_line_bytes"]),
        "skill_md_tokens":s["skill_md_bytes"].as_u64().map(|n|n.div_ceil(4))})
        })
        .collect::<Vec<_>>();
    let toolsets = toolsets
        .iter()
        .map(|s| {
            json!({"toolset":string(&s["toolset"]),"tool_count":count(&s["tool_count"]),
        "schema_tokens":tokens(&s["json_bytes"])})
        })
        .collect::<Vec<_>>();
    json!({"skills":skills,"toolsets":toolsets})
}
pub fn render_context_grid(p: &Value) -> Vec<String> {
    let mut cells = ["·"; 100];
    let max = count(&p["context_max"]);
    let mut i = 0;
    if max > 0 {
        for cat in array(&p["categories"]) {
            let n = count(&cat["tokens"]);
            if n == 0 {
                continue;
            }
            let len = (n as f64 / max as f64 * 100.)
                .round_ties_even()
                .clamp(1., 100.) as usize;
            let end = (i + len).min(100);
            cells[i..end].fill(glyph(cat));
            i = end;
        }
    }
    cells.chunks(20).map(|row| row.join(" ")).collect()
}
pub fn render_context_category_lines(p: &Value) -> Vec<String> {
    let mut lines = vec![String::from("Context usage")];
    let max = count(&p["context_max"]);
    let total = count(&p["estimated_total"]);
    let denom = if max == 0 { total.max(1) } else { max };
    let row = |g: &str, label: &str, n: u64| {
        format!(
            "{g} {label:<18} {:>9} {:>5.1}%",
            commas(n),
            n as f64 / denom as f64 * 100.
        )
    };
    for c in array(&p["categories"]) {
        lines.push(row(glyph(c), string(&c["label"]), count(&c["tokens"])));
    }
    if lines.len() == 1 {
        lines.push("No data yet".into());
    } else if max > 0 {
        lines.push(row("·", "Free space", max.saturating_sub(total)));
    }
    lines
}
pub fn render_context_details_lines(d: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for (key, title) in [("toolsets", "Toolsets"), ("skills", "Skills")] {
        let rows = array(&d[key]);
        if rows.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(title.into());
        for row in rows.iter().take(15) {
            if key == "toolsets" {
                lines.push(format!(
                    "{:<24} {:>3} {:>8}",
                    string(&row["toolset"]),
                    count(&row["tool_count"]),
                    commas(count(&row["schema_tokens"]))
                ));
            } else {
                let mut name = string(&row["name"]).to_owned();
                if name.chars().count() > 28 {
                    name = name.chars().take(27).chain(['…']).collect();
                }
                let md = row["skill_md_tokens"]
                    .as_u64()
                    .map(|n| format!("~{:>8}", commas(n)))
                    .unwrap_or_else(|| "N/A".into());
                lines.push(format!(
                    "{name:<28} {:>6} {md}",
                    commas(count(&row["index_tokens"]))
                ));
            }
        }
        if rows.len() > 15 {
            lines.push(format!("and {} more", rows.len() - 15));
        }
    }
    lines
}
pub fn render_context_breakdown_lines(
    p: &Value,
    details: Option<&Value>,
    grid: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    if grid {
        lines.extend(render_context_grid(p));
        lines.push(String::new());
    }
    lines.extend(render_context_category_lines(p));
    let max = count(&p["context_max"]);
    if max > 0 {
        let mark = if p["context_estimated"] == true {
            "~"
        } else {
            ""
        };
        lines.push(String::new());
        lines.push(format!(
            "Window: {mark}{} / {} ({}%)",
            commas(count(&p["context_used"])),
            commas(max),
            count(&p["context_percent"])
        ));
        if let Some(s) = p["context_source"].as_str() {
            lines.push(format!("Source: {s}"));
        }
    }
    for key in ["prompt_cache", "prompt_cache_miss"] {
        if let Some(line) = p[key].as_str() {
            lines.push(line.into());
        }
    }
    if let Some(d) = details {
        lines.extend(render_context_details_lines(d));
    }
    lines
}

pub fn offer_codex_native_compaction(agent: &Value, home: &Path) -> Option<String> {
    let platform = string(&agent["platform"]);
    if agent["codex_responses_native_compaction"] != false
        || agent["is_codex_compaction_route"] != true
        || agent["compression_enabled"] != true
        || agent["compression_checkpoint_required"] == true
        || !matches!(platform, "cli" | "tui" | "desktop")
        || agent["oneshot"] == true
    {
        return None;
    }
    std::fs::File::create_new(home.join(".codex_native_compaction_notice")).ok()?;
    let host = if platform == "cli" {
        ""
    } else {
        " on the gateway host"
    };
    Some(format!("This profile has Codex native compaction turned off. To let OpenAI compact long chats, run amateras config set compression.codex_responses_native auto for this profile{host}. To keep Amateras summaries, leave the setting off."))
}
pub fn build_codex_gpt5_autoraise_notice(auto: &Value, length: u64) -> Option<(String, String)> {
    let name = string(&auto["model"])
        .trim()
        .rsplit('/')
        .next()?
        .to_lowercase();
    let model = if name.is_empty() { "5.5" } else { &name };
    let cap = if length > 0 {
        (length as f64 / 1000.).round_ties_even() as u64
    } else if model.starts_with("gpt-5.3-codex-spark") {
        128
    } else {
        272
    };
    let from = (auto["from"].as_f64()? * 100.).round_ties_even() as i64;
    let to = (auto["to"].as_f64()? * 100.).round_ties_even() as i64;
    Some((format!("{name}:{from}:{to}"),format!("ℹ Codex {model} caps context at {cap}K, so auto-compaction was raised to {to}% (from {from}%) to use more of the window before summarizing.\n  Opt back out: amateras config set compression.codex_gpt55_autoraise false")))
}
pub fn emit_compression_summary(agent: &mut Value, settings: &Value, home: &Path) -> Vec<String> {
    let c = &agent["context_compressor"];
    let len = count(&c["context_length"]);
    let enabled = settings["enabled"] == true;
    let mut warning = None;
    if enabled && settings["autoraise_notice_enabled"] == true {
        let marker = home.join(".codex_gpt55_autoraise_notice");
        if let Some((key, text)) =
            build_codex_gpt5_autoraise_notice(&agent["_compression_threshold_autoraised"], len)
        {
            if std::fs::read_to_string(&marker).unwrap_or_default().trim() != key {
                warning = Some(text);
                let _ = std::fs::create_dir_all(home);
                let _ = std::fs::write(marker, key);
            }
        }
    }
    let mut lines = Vec::new();
    if agent["quiet_mode"] != true {
        let detail = if enabled {
            let pct = (c["threshold_percent"]
                .as_f64()
                .or_else(|| settings["threshold"].as_f64())
                .unwrap_or_default()
                * 100.) as i64;
            let cap = if c["effective_threshold_cap"].is_number()
                && c["threshold_tokens"] == c["effective_threshold_cap"]
            {
                format!(
                    " (capped at {} tokens)",
                    commas(count(&c["threshold_tokens_cap"]))
                )
            } else {
                String::new()
            };
            format!(
                "compress at {pct}% = {}{cap}",
                commas(count(&c["threshold_tokens"]))
            )
        } else {
            "auto-compression disabled".into()
        };
        lines.push(format!(
            "📊 Context limit: {} tokens ({detail})",
            commas(len)
        ));
        lines.extend(warning.clone());
    }
    if agent.is_object() {
        agent["_compression_warning"] = json!(warning);
        agent["_compression_feasibility_checked"] = json!(false);
    }
    lines
}

const MERGED: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const PRIOR: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const REPLAY: &str = "[STILL IN PROGRESS — this is the active request, restated after the compaction boundary because it was not finished yet. Continue it; do not start over.]";
const MARKERS: [&str;2] = [
    "Continue from the compressed conversation context above. This marker exists because no human user turn was available.",
    "Continue from the compressed conversation context above. This marker exists because the compacted transcript contained no preserved user turn."
];
fn is_summary(m: &Value, text: &str) -> bool {
    m["_compressed_summary"] == true
        || text.starts_with("[CONTEXT SUMMARY]:")
        || text.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY]")
        || text.contains(MERGED)
}
fn flattened(m: &Value) -> String {
    if let Some(s) = m["content"].as_str() {
        return s.trim().into();
    }
    array(&m["content"])
        .iter()
        .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}
pub fn is_compaction_summary_message(row: &Value) -> bool {
    row.is_object() && is_summary(row, &flattened(row))
}

pub fn project_compaction_message_for_display(m: &Value) -> Option<Value> {
    let mut out = m.as_object()?.clone();
    let text = flattened(m);
    let mut visible = text.as_str();
    let summary = is_summary(m, visible);
    if summary {
        visible = if let Some((prior, _)) = visible.split_once(MERGED) {
            prior.trim().trim_start_matches(PRIOR).trim()
        } else {
            visible.split_once(END).map_or("", |(_, s)| s.trim_start())
        };
        if visible.is_empty() && (m["role"] != "assistant" || array(&m["tool_calls"]).is_empty()) {
            return None;
        }
        for k in [
            "_compressed_summary",
            "tool_calls",
            "finish_reason",
            "reasoning",
            "reasoning_content",
            "reasoning_details",
            "codex_reasoning_items",
            "codex_message_items",
        ] {
            out.remove(k);
        }
        if m["display_kind"] != "content_refused" {
            out.remove("display_kind");
        }
    }
    if m["role"] == "user" {
        if MARKERS.contains(&visible) {
            return None;
        }
        for marker in MARKERS {
            visible = visible.trim_start_matches(marker).trim_start();
        }
        visible = visible.trim_start_matches(REPLAY).trim_start();
    }
    if summary || visible != text {
        out.insert("content".into(), json!(visible));
    }
    Some(Value::Object(out))
}
pub fn compaction_summary(m: &Value) -> Option<Value> {
    let content = flattened(m);
    if !is_summary(m, &content) {
        return None;
    }
    let mut body = content
        .split_once(MERGED)
        .map_or(content.as_str(), |(_, v)| v.trim_start());
    body = body.split_once(END).map_or(body, |(v, _)| v);
    if body.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY]") {
        body = body.split_once('\n').map_or("", |(_, v)| v);
    }
    let mut text = body
        .trim_start_matches("[CONTEXT SUMMARY]:")
        .trim()
        .to_owned();
    let mut recovery = None;
    for heading in [
        "## User Messages (verbatim, newest first)",
        "## Context Recovery",
    ] {
        if let Some(start) = text.find(heading) {
            let end = text[start..]
                .find("\n## ")
                .map_or(text.len(), |n| start + n + 1);
            if heading == "## Context Recovery" {
                recovery = Some(text[start..end].to_owned());
            }
            text.replace_range(start..end, "");
        }
    }
    let n = recovery
        .as_deref()
        .unwrap_or(&text)
        .split("The ")
        .skip(1)
        .filter_map(|s| {
            s.split_once(" compacted message(s) remain fully preserved")?
                .0
                .parse::<u64>()
                .ok()
        })
        .last();
    let mut summary = text
        .lines()
        .filter(|s| {
            s.trim() != "Historical only; newer protected-tail messages after this summary win."
        })
        .collect::<Vec<_>>()
        .join("\n");
    while summary.contains("\n\n\n") {
        summary = summary.replace("\n\n\n", "\n\n");
    }
    Some(json!({"summary":summary.trim(),"compacted_messages":n}))
}

use crate::agent::{
    compaction::context_accounting::{anchored_reading_with, UsageAnchor},
    model_metadata::RequestEstimator,
    system_prompt::RequestState,
};

/// Resolve the same history prefix used by the owner. A prior turn's
/// reasoning must not be counted again when extending its base anchor.
#[derive(Default)]
pub struct SessionReading<'a> {
    pub model: &'a str,
    pub compressor: Value,
    pub turn_base: Option<&'a UsageAnchor>,
    pub last: Option<&'a UsageAnchor>,
    pub estimator: RequestEstimator<'a>,
}
impl SessionReading<'_> {
    pub fn compute_session_context_breakdown(
        &self,
        request: &RequestState,
        messages: &[Value],
    ) -> Value {
        let anchored = |anchor: &UsageAnchor, stale: bool| {
            anchored_reading_with(messages, anchor, |rows| {
                self.estimator.estimate_messages(rows, stale)
            })
        };
        let reading = self
            .turn_base
            .and_then(|a| anchored(a, false))
            .or_else(|| self.last.and_then(|a| anchored(a, true)))
            .map(|(used, source)| (used as u64, source));
        let mut result = request.prompt.snapshot(
            &request.tools,
            self.estimator.estimate_messages(messages, false) as u64,
            &self.compressor,
            reading,
        );
        result["model"] = Value::String(self.model.into());
        result
    }
}

pub fn matches_context_sources(value: &str) -> bool {
    matches!(
        value,
        "local_estimate" | "provider_usage" | "provider_usage_plus_estimate"
    )
}

crate::native::patterns::compiled!(
    COMPACTED_COUNT_PATTERN,
    r#"The (\d+) compacted message\(s\) remain fully preserved"#
);

crate::native::patterns::compiled!(
    SKILLS_BLOCK_PATTERN,
    r#"(?s)<available_skills>.*?</available_skills>"#
);

crate::native::inputs::fields! {
    Message {
        content,
    }
    Payload {
        categories || [],
        context_estimated,
        context_max || 0,
        context_percent || 0,
        context_source,
        context_used || 0,
        estimated_total || 0,
        outcome,
        prompt_cache,
        prompt_cache_miss,
        scope,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Details {
        skills || [],
        toolsets || [],
    }
    Entry {
        index_line_bytes,
        skill_md_bytes,
    }
    Record {
        attempt_id,
        aux_model || null,
        aux_provider || null,
        commit_status,
        failure_class,
        has_focus_topic,
        history_rewritten,
        method,
        overflow_reason,
        route,
        session_id,
        split_status,
        trigger_source,
    }
    Tool {
        function,
    }
}

pub const GRID_ROWS: usize = 5;
pub const DETAILS_TABLE_LIMIT: usize = 15;
