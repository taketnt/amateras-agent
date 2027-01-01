use serde_json::{json, Value};
use std::ops::Range;

pub fn pending_tool_round(messages: &[Value]) -> Range<usize> {
    let end = messages
        .iter()
        .rposition(|m| matches!(m["role"].as_str(), Some("assistant" | "tool")))
        .map_or(0, |i| i + 1);
    let mut start = end;
    while start > 0 && messages[start - 1]["role"] == "tool" {
        start -= 1;
    }
    start..end
}

pub fn append_text_to_content(content: &Value, text: &str, prepend: bool) -> Value {
    match content {
        Value::Null => Value::String(text.into()),
        Value::Array(blocks) => {
            let mut result = blocks.clone();
            let block = json!({"type":"text","text":text});
            if prepend {
                result.insert(0, block);
            } else {
                result.push(block);
            }
            Value::Array(result)
        }
        _ => {
            let original = content
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| content.to_string());
            Value::String(if prepend {
                format!("{text}{original}")
            } else {
                format!("{original}{text}")
            })
        }
    }
}

pub fn resolve_model_threshold(
    model: &str,
    thresholds: &Value,
    default: f64,
    provider: &str,
) -> f64 {
    if model.is_empty() {
        return default;
    }
    let provider = provider.trim().to_lowercase();
    thresholds
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let (needle, scoped) = match key.split_once(':') {
                Some((scope, s)) if scope.trim().to_lowercase() == provider => (s, true),
                Some(_) => return None,
                None => (key.as_str(), false),
            };
            if !model.contains(needle) {
                return None;
            }
            let ratio = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
            Some(((needle.chars().count(), scoped, key), ratio))
        })
        .max_by_key(|entry| entry.0)
        .map_or(default, |entry| entry.1)
}

pub fn lean_trigger_limit(tokens: usize, threshold: usize, floor: bool) -> usize {
    if threshold == 0 || !floor && threshold <= 2000 {
        tokens
    } else {
        tokens.min(threshold / 2)
    }
}

use super::{
    assembly::template_visible_role,
    cut_plan::{self, CutWindow},
    policy::CompactionPolicy,
    row_kinds::is_summary_carrier,
    session::rough_tokens,
};
pub fn compress_window(rows: &[Value], policy: CompactionPolicy, pin_task: bool) -> CutWindow {
    let n = rows.len();
    let system = usize::from(rows.first().is_some_and(|m| m["role"] == "system"));
    let probe = system
        .saturating_add(policy.protect_first_n)
        .saturating_add(4)
        .min(n);
    let resumed = rows[system..probe].iter().any(is_summary_carrier);
    let extra = if pin_task {
        1
    } else if resumed {
        0
    } else {
        policy.protect_first_n
    };
    let head = cut_plan::align_boundary_forward(rows, system.saturating_add(extra).min(n));
    let (mut tail, _) = cut_plan::walk_tail_budget(
        rows,
        head,
        policy.tail_budget,
        policy.protect_last_n,
        true,
        |i| rough_tokens(&rows[i..=i], policy.image_cost),
    );
    tail = cut_plan::align_boundary_backward(rows, tail);
    let visible = rows[..head]
        .iter()
        .any(|row| matches!(template_visible_role(row), Some("assistant" | "user")));
    if let Some(latest) = cut_plan::find_last_user_idx(rows, 0) {
        tail = tail.min(latest);
        if tail == latest && latest > head + 1 {
            let bridge = match rows[latest - 1]["role"].as_str() {
                Some("tool") => cut_plan::align_boundary_backward(rows, latest),
                Some("assistant") => latest - 1,
                _ => latest,
            };
            if bridge > head && (visible || template_visible_role(&rows[bridge]).is_some()) {
                tail = bridge;
            }
        }
    }
    if !visible && tail < n {
        if let Some((i, "user")) = rows[tail..]
            .iter()
            .enumerate()
            .find_map(|(i, r)| template_visible_role(r).map(|role| (i, role)))
        {
            tail += i;
        }
    }
    let pending = pending_tool_round(rows);
    if !pending.is_empty() {
        tail = tail.min(cut_plan::align_boundary_backward(rows, pending.start));
    }
    CutWindow::new(head as isize, tail.max(head) as isize, n)
}

pub const ORDERED_COMPRESSOR_ATTEMPT_STATE_FIELDS: &[&str] = &[
    "_previous_summary",
    "_summary_has_user_turn",
    "compression_count",
    "_last_compression_savings_pct",
    "_ineffective_compression_count",
    "_anti_thrash_recovery_deadline",
    "_fallback_compression_streak",
    "_verify_compaction_cleared_threshold",
    "_last_compression_made_progress",
    "_summary_failure_cooldown_until",
    "_cooldown_persist_failed",
    "_last_summary_error",
    "_consecutive_timeout_failures",
    "_consecutive_truncation_failures",
    "_last_summary_dropped_count",
    "_last_summary_fallback_used",
    "_last_compress_aborted",
    "_last_summary_auth_failure",
    "_last_summary_network_failure",
    "_last_summary_empty_content_failure",
    "_last_summary_truncated_failure",
    "_last_summary_overload_failure",
    "_last_summary_server_failure",
    "_consecutive_overload_aborts",
    "_last_summary_overload_degraded",
    "_last_aux_model_failure_error",
    "_last_aux_model_failure_model",
    "_last_aux_resolved_model",
    "_summary_model_fallen_back",
    "summary_model",
    "_last_compression_telemetry",
    "_active_compression_telemetry",
    "_compression_telemetry_seed",
    "_proactive_prune_rearm_tokens",
    "_proactive_prune_cold_credit",
];

pub const ORDERED_NEWEST_TURN_ONLY_BUDGET_KEYS: &[&str] = &["reasoning", "reasoning_content"];

pub fn matches_summary_keeps_pruned_form(value: &str) -> bool {
    matches!(value, "clarify")
}

pub const ORDERED_ALWAYS_REPLAYED_BUDGET_KEYS: &[&str] =
    &["codex_reasoning_items", "codex_message_items"];

crate::native::patterns::compiled!(
    PATH_MENTION_PATTERN,
    r#"(?:/|~/?|[A-Za-z]:\\)[^\s`'\")\]}<>]+"#
);

crate::native::patterns::compiled!(
    GATEWAY_REPLY_POINTER_PATTERN,
    r#"(?s)\A(?:\[Triggering message id: [^\n]*\]\n\n)?\[Replying to(?: your previous message| an earlier scheduled cron delivery \([^)\n]*\))?: ".*?"\]\n\n"#
);

crate::native::inputs::fields! {
    Msg {
        reasoning,
        reasoning_content,
        reasoning_details,
        role,
        row_id ["_row_id"],
        tool_call_id || "",
        tool_name || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
        type_field ["type"],
    }
    Row {
        error,
    }
    Snapshot {
        cooldown_persist_failed ["_cooldown_persist_failed"] => false,
    }
}

pub const CHARS_PER_TOKEN: usize = 4;
pub const FALLBACK_TURN_MAX_CHARS: usize = 700;
pub const LEAN_TAIL_DEMOTE_MIN_CHARS: usize = 1_500;
pub const TAIL_MAX_THRESHOLD_FRACTION: f64 = 0.50;
pub const MARGINAL_HEADROOM_FRACTION: f64 = 0.10;
pub const LARGE_INPUT_FRACTION: f64 = 0.25;

crate::native::inputs::selectors! {
    @module membership;
    Snapshot {
        summary_failure_cooldown_until ["_summary_failure_cooldown_until"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        reasoning_or_reasoning_content ["reasoning", "reasoning_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    After {
        content,
    }
    Before {
        content,
    }
    Msg {
        api_content,
    }
    Original {
        role,
        tool_call_id || "",
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_not_tool ["role"] ne => "tool",
    }
    Original {
        role_is_tool ["role"] eq => "tool",
    }
}
