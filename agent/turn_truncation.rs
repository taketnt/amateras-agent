//! Length continuation and interrupted stream bookkeeping. No I/O.
use serde_json::{json, Value};

pub fn partial_result(
    messages: &[Value],
    api_calls: u32,
    answer: &str,
    error: Option<&str>,
    failed: bool,
) -> Value {
    let mut result = json!({"final_response":answer,"messages":messages,"api_calls":api_calls,
        "completed":false,"error":error.unwrap_or(answer)});
    result[if failed { "failed" } else { "partial" }] = json!(true);
    result
}

pub fn boosted_output_cap(
    requested: Option<u64>,
    n: u32,
    base: Option<u64>,
    limit: Option<u64>,
) -> u64 {
    let requested = requested.filter(|v| *v > 0);
    let base = base.filter(|v| *v > 0).or(requested).unwrap_or(4096);
    let anchor = requested.unwrap_or(base);
    let ceiling = limit.filter(|v| *v > 0).unwrap_or(u64::MAX);
    if anchor >= ceiling {
        return anchor;
    }
    base.saturating_mul(1u64 << n.min(63))
        .max(requested.unwrap_or(0))
        .min(32768.max(anchor.saturating_mul(2)))
        .min(ceiling)
}

pub fn prompt_filled_window(prompt: u64, context: u64) -> bool {
    context > 0 && prompt > 0 && context.saturating_sub(prompt) < 512
}

pub fn collapse_continuation_trail(
    messages: &mut Vec<Value>,
    user_idx: Option<usize>,
    finish: &str,
    parts: Option<&[(String, bool)]>,
    join_visible: impl FnOnce(&[(String, bool)]) -> String,
) -> String {
    if parts.is_none() && user_idx.is_none_or(|i| i >= messages.len()) {
        return String::new();
    }
    let start = user_idx.map_or(0, |i| i.saturating_add(1).min(messages.len()));
    let mut collected = Vec::new();
    let mut found = false;
    let tail = messages.split_off(start);
    for m in tail {
        if m["_length_continuation_fragment"] == true || m["_length_continuation_nudge"] == true {
            found = true;
            if m["_length_continuation_fragment"] == true {
                if let Some(text) = m["content"].as_str().filter(|t| !t.is_empty()) {
                    collected.push((text.into(), false));
                }
            }
        } else {
            messages.push(m);
        }
    }
    if !found && parts.is_none() {
        return String::new();
    }
    let partial = join_visible(parts.unwrap_or(&collected)).trim().to_owned();
    if !partial.is_empty() {
        messages.push(json!({"role":"assistant","content":partial,"finish_reason":finish}));
    }
    partial
}

#[derive(Default)]
pub struct TruncationState {
    pub length_retries: u32,
    pub tool_retries: u32,
    pub parts: Vec<(String, bool)>,
    pub disable_reasoning: bool,
    pub incomplete_retries: u32,
    pub reasoning_only_streak: u32,
}

#[derive(Debug, PartialEq)]
pub enum TruncationVerdict {
    RetryTool(u64),
    ContinueText,
    CollapsePartial,
    ConsiderFallback,
    Stop(&'static str),
}

#[derive(Default)]
pub struct TruncationInput<'a> {
    pub mode: &'a str,
    pub finish: &'a str,
    pub stub: bool,
    pub overflow_terminal: bool,
    pub repeated: bool,
    pub exhausted_thinking: bool,
    pub window_filled: bool,
    pub requested: Option<u64>,
    pub output_limit: Option<u64>,
    pub base: Option<u64>,
    pub continuation_prompt: &'a str,
}

impl TruncationState {
    pub fn recover_from_truncation(
        &mut self,
        mut row: Value,
        messages: &mut Vec<Value>,
        e: &TruncationInput<'_>,
    ) -> TruncationVerdict {
        use TruncationVerdict::*;
        if e.overflow_terminal {
            return Stop("context_overflow");
        }
        if !row.is_object() {
            return Stop("truncated");
        }
        let tools = row["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
        if !tools && (e.repeated || e.exhausted_thinking) {
            return Stop("truncated");
        }
        if !matches!(
            e.mode,
            "chat_completions" | "bedrock_converse" | "anthropic_messages" | "codex_responses"
        ) {
            return Stop("truncated");
        }
        if tools {
            if self.tool_retries >= 4 {
                return Stop(if e.stub { "timeout" } else { "truncated" });
            }
            self.tool_retries += 1;
            return RetryTool(boosted_output_cap(
                e.requested,
                self.tool_retries,
                e.base,
                e.output_limit,
            ));
        }
        self.length_retries = self.length_retries.saturating_add(1);
        if let Some(content) = row["content"].as_str().filter(|s| !s.is_empty()) {
            self.parts.push((content.into(), e.stub));
            row["role"] = json!("assistant");
            row["finish_reason"] = json!(e.finish);
            row["_length_continuation_fragment"] = json!(true);
            messages.push(row);
        } else if !e.stub {
            self.disable_reasoning = true;
        }
        if self.length_retries >= 4 || e.window_filled {
            self.disable_reasoning = false;
            return CollapsePartial;
        }
        messages.push(json!({"role":"user","content":e.continuation_prompt,"_length_continuation_nudge":true}));
        ContinueText
    }

    pub fn continue_codex_incomplete(
        &mut self,
        messages: &mut Vec<Value>,
        mut incoming: Value,
        reasoning_only: bool,
        same_visible: bool,
        nudge: &str,
    ) -> TruncationVerdict {
        self.incomplete_retries = self.incomplete_retries.saturating_add(1);
        self.reasoning_only_streak = if reasoning_only {
            self.reasoning_only_streak.saturating_add(1)
        } else {
            0
        };
        let replayable = incoming["content"].as_str().is_some_and(|s| !s.is_empty())
            || ["codex_message_items", "codex_reasoning_items"]
                .iter()
                .any(|k| incoming[*k].as_array().is_some_and(|a| !a.is_empty()));
        if incoming.is_object() && (replayable || reasoning_only) {
            incoming["role"] = json!("assistant");
            incoming["finish_reason"] = json!("incomplete");
            if let Some(prior) = messages.last_mut().filter(|m| {
                same_visible && m["role"] == "assistant" && m["finish_reason"] == "incomplete"
            }) {
                position_continuation_after_prior(prior, &mut incoming);
                for key in [
                    "content",
                    "reasoning",
                    "reasoning_content",
                    "reasoning_details",
                    "codex_reasoning_items",
                    "codex_message_items",
                ] {
                    let Some(value) = incoming.get(key) else {
                        continue;
                    };
                    if key == "codex_reasoning_items" {
                        if let (Some(old), Some(new)) =
                            (prior[key].as_array_mut(), value.as_array())
                        {
                            old.extend(new.iter().cloned());
                            continue;
                        }
                    }
                    prior[key] = value.clone();
                }
            } else {
                messages.push(incoming);
            }
        }
        if self.reasoning_only_streak >= 3 {
            return TruncationVerdict::ConsiderFallback;
        }
        if self.incomplete_retries >= 3 && !reasoning_only {
            return TruncationVerdict::Stop("incomplete_response");
        }
        if (!replayable || self.incomplete_retries >= 2)
            && messages.last().is_some_and(|m| m["role"] == "assistant")
        {
            messages.push(json!({"role":"user","content":nudge}));
        }
        TruncationVerdict::ContinueText
    }
}

pub fn position_continuation_after_prior(prior: &Value, incoming: &mut Value) {
    const FIELDS: [&str; 2] = ["codex_reasoning_items", "codex_message_items"];
    let last = FIELDS
        .iter()
        .flat_map(|key| prior[*key].as_array().into_iter().flatten())
        .filter_map(|item| item["_codex_output_index"].as_i64())
        .max()
        .unwrap_or(-1);
    if last < 0 || !incoming.is_object() {
        return;
    }
    for key in FIELDS {
        if let Some(rows) = incoming.get_mut(key).and_then(Value::as_array_mut) {
            for row in rows {
                if let Some(index) = row["_codex_output_index"].as_i64() {
                    row["_codex_output_index"] =
                        json!(index.saturating_add(last).saturating_add(1));
                }
            }
        }
    }
}
