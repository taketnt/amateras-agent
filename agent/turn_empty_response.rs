//! Empty response decisions only. The caller owns waits, fallback selection and any next request.
use serde_json::{json, Value};
/// Provider and pricing adapters supply the per-streak guard for this session.
pub trait EmptyGuard {
    type Usage: Copy;
    fn record_empty_attempt(
        &mut self,
        retries: usize,
        model: &str,
        provider: &str,
        finish: &str,
        usage: Option<Self::Usage>,
        generated: bool,
    );
    fn empty_retry_budget(&self, usage: Option<Self::Usage>) -> usize;
    fn deterministic_empty(&self) -> bool;
    fn streak_cost_usd(&self) -> Option<f64>;
}

pub const NOTIFICATION_NO_REPLY_EXIT: &str = "notification_no_reply";
pub const MACHINERY_NO_REPLY_ROW: &str = "[SILENT]";
const TOOL_HINT:&str="You just executed tool calls but returned an empty response. Please process the tool results above and continue with the task.";
const INCOMPLETE_HINT:&str="[System: Your previous response contained only internal reasoning and never produced a visible answer or tool call. Do not keep thinking. Produce your final answer as plain text now (or make the tool call you were planning).]";

pub fn notification_turn_without_tool_round(messages: &[Value]) -> bool {
    for row in messages.iter().rev() {
        match row["role"].as_str() {
            Some("tool") => return false,
            Some("user") => {
                return matches!(
                    row["display_kind"].as_str(),
                    Some(
                        "internal_notification" | "process_complete" | "async_delegation_complete"
                    )
                )
            }
            _ => {}
        }
    }
    false
}

pub fn add_empty_response_retry_hint(api_messages: &mut [Value], hint: &str) -> String {
    let Some(row) = api_messages.last_mut() else {
        return String::new();
    };
    if hint.is_empty() || !matches!(row["role"].as_str(), Some("user" | "tool")) {
        return String::new();
    }
    let suffix = format!("\n\n{hint}");
    if let Some(parts) = row["content"].as_array_mut() {
        parts.push(json!({"type":"text","text":suffix}));
    } else {
        let current = row["content"].as_str().unwrap_or("");
        row["content"] = json!(format!("{current}{suffix}"));
    }
    suffix
}

#[derive(Default)]
pub struct EmptyState<G> {
    pub guard: G,
    pub empty_retries: usize,
    pub thinking_retries: u8,
    pub post_tool_retried: bool,
    pub last_content_with_tools: Option<String>,
    pub housekeeping_only: bool,
    pub previewed: bool,
    pub reused_text: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum EmptyResponseVerdict {
    Complete {
        text: String,
        exit: &'static str,
    },
    Nudge(&'static str),
    Wait {
        seconds: f64,
        attempt: usize,
        budget: usize,
    },
    ConsiderFallback {
        deterministic: bool,
    },
    Exhausted {
        estimated_usd: Option<f64>,
    },
}

pub struct EmptyInput<'a, U> {
    pub model: &'a str,
    pub provider: &'a str,
    pub finish_reason: &'a str,
    pub usage: Option<U>,
    pub delivered_text: &'a str,
    pub reply_held: bool,
    pub fallback_available: bool,
    pub jitter: f64,
}

impl<G: EmptyGuard> EmptyState<G> {
    pub fn housekeeping_reply_line(&self, strip: impl Fn(&str) -> String) -> Option<String> {
        let text = self.last_content_with_tools.as_deref()?;
        if text.is_empty() || !self.housekeeping_only {
            return None;
        }
        Some(strip(text).trim().to_owned())
    }
    pub fn take_housekeeping_reply_line(
        &mut self,
        held: bool,
        strip: impl Fn(&str) -> String,
    ) -> Option<String> {
        let line = self.housekeeping_reply_line(strip)?;
        self.last_content_with_tools = None;
        self.housekeeping_only = false;
        if !held {
            self.previewed = true;
            self.reused_text = Some(line.clone());
        }
        Some(line)
    }
    pub fn fallback_activated(&mut self, api_calls: &mut usize, compression_blocked: &mut bool) {
        self.empty_retries = 0;
        *api_calls = api_calls.saturating_sub(1);
        *compression_blocked = false;
    }
    pub fn terminal_empty(
        &self,
        messages: &mut Vec<Value>,
        mut row: Value,
    ) -> EmptyResponseVerdict {
        while messages.last().is_some_and(|m| {
            [
                "_thinking_prefill",
                "_empty_recovery_synthetic",
                "_empty_terminal_sentinel",
            ]
            .iter()
            .any(|k| m[*k] == true)
        }) {
            messages.pop();
        }
        if !row.is_object() {
            row = json!({});
        }
        row["role"] = json!("assistant");
        row["content"] = json!("(empty)");
        row["_empty_terminal_sentinel"] = json!(true);
        messages.push(row);
        EmptyResponseVerdict::Exhausted {
            estimated_usd: self.guard.streak_cost_usd(),
        }
    }

    pub fn recover_empty_response(
        &mut self,
        messages: &mut Vec<Value>,
        mut row: Value,
        input: EmptyInput<'_, G::Usage>,
        strip: impl Fn(&str) -> String,
    ) -> EmptyResponseVerdict {
        use EmptyResponseVerdict::*;
        let partial = strip(input.delivered_text);
        if !partial.trim().is_empty() {
            self.previewed = false;
            return Complete {
                text: partial.trim().into(),
                exit: "partial_stream_recovery",
            };
        }
        if !row.is_object() {
            row = json!({});
        }
        if input.finish_reason != "tool_calls" && notification_turn_without_tool_round(messages) {
            row["role"] = json!("assistant");
            row["content"] = json!(MACHINERY_NO_REPLY_ROW);
            row["display_kind"] = json!("hidden");
            messages.push(row);
            return Complete {
                text: String::new(),
                exit: NOTIFICATION_NO_REPLY_EXIT,
            };
        }
        if let Some(text) = self.take_housekeeping_reply_line(input.reply_held, &strip) {
            self.empty_retries = 0;
            return Complete {
                text,
                exit: "fallback_prior_turn_content",
            };
        }
        let raw = row["content"].as_str().unwrap_or_default();
        let lower = raw.to_ascii_lowercase();
        let inline = ["<think>", "<thinking>", "<reasoning>"]
            .iter()
            .any(|tag| lower.contains(*tag));
        if messages.iter().rev().take(5).any(|v| v["role"] == "tool")
            && !self.post_tool_retried
            && !inline
        {
            self.post_tool_retried = true;
            self.last_content_with_tools = None;
            self.housekeeping_only = false;
            return Nudge(TOOL_HINT);
        }
        let generated = inline
            || ["reasoning", "reasoning_content", "reasoning_details"]
                .iter()
                .any(|k| {
                    row[*k].as_str().is_some_and(|v| !v.is_empty())
                        || row[*k].as_array().is_some_and(|v| !v.is_empty())
                });
        if generated && self.thinking_retries < 2 {
            self.thinking_retries += 1;
            return Nudge(INCOMPLETE_HINT);
        }
        if strip(raw).trim().is_empty() {
            self.guard.record_empty_attempt(
                self.empty_retries,
                input.model,
                input.provider,
                input.finish_reason,
                input.usage,
                generated,
            );
            let budget = self.guard.empty_retry_budget(input.usage);
            let deterministic = self.guard.deterministic_empty();
            if !deterministic && self.empty_retries < budget {
                let seconds = (5.0 * 2f64.powi(self.empty_retries.min(4) as i32)).min(60.0)
                    * (1.0 + 0.5 * input.jitter.clamp(0.0, 1.0));
                self.empty_retries += 1;
                return Wait {
                    seconds,
                    attempt: self.empty_retries,
                    budget,
                };
            }
            if input.fallback_available {
                return ConsiderFallback { deterministic };
            }
        }
        self.terminal_empty(messages, row)
    }
}
