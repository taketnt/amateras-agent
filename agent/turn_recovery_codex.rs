//! Codex response shape and replay recovery. No credentials leave the caller.
use super::error_classifier::{classify_api_error, ClassifiedError};
use serde_json::{json, Value};

pub fn is_codex_token_expired(status: Option<u16>, reason: &str) -> bool {
    status == Some(401) && reason.trim().eq_ignore_ascii_case("token_expired")
}

pub fn is_xai_bad_credentials_403(provider: &str, status: Option<u16>, message: &str) -> bool {
    let lower = message.to_lowercase();
    provider == "xai-oauth"
        && status == Some(403)
        && (lower.contains("bad-credentials")
            || lower.contains("oauth2 access token could not be validated"))
}

#[derive(Debug)]
pub struct ReplayState {
    pub enabled: bool,
    pub rejected: bool,
    last_visit: Option<u64>,
}
impl Default for ReplayState {
    fn default() -> Self {
        Self {
            enabled: true,
            rejected: false,
            last_visit: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReplayRepair {
    None,
    ForeignItems(usize),
    Stripped {
        messages: usize,
        items: usize,
        disabled: bool,
    },
}
impl ReplayState {
    pub fn reset_codex_reasoning_replay(&mut self) {
        self.enabled = true;
        self.rejected = false;
    }

    pub fn recover_stale_codex_reasoning(
        &mut self,
        visit: u64,
        mode: &str,
        messages: &mut [Value],
        api_messages: &mut [Value],
        drop_unverified: impl FnOnce(&mut [Value], &mut [Value]) -> usize,
    ) -> ReplayRepair {
        if self.last_visit == Some(visit)
            || mode != "codex_responses"
            || !self.enabled
            || !messages.iter().any(|m| {
                m["role"] == "assistant"
                    && m["codex_reasoning_items"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
            })
        {
            return ReplayRepair::None;
        }
        let removed = drop_unverified(messages, api_messages);
        if removed > 0 {
            return ReplayRepair::ForeignItems(removed);
        }
        self.last_visit = Some(visit);
        self.enabled = !self.rejected;
        self.rejected = true;
        let (mut count, mut items) = (0, 0);
        for m in messages {
            if let Some(Value::Array(v)) = m
                .as_object_mut()
                .and_then(|o| o.remove("codex_reasoning_items"))
            {
                count += 1;
                items += v.len();
            }
        }
        for m in api_messages {
            if let Some(o) = m.as_object_mut() {
                o.remove("codex_reasoning_items");
            }
        }
        ReplayRepair::Stripped {
            messages: count,
            items,
            disabled: !self.enabled,
        }
    }
}

pub fn codex_soft_failure_error(response: &Value) -> Value {
    let mut out = json!({});
    match &response["error"] {
        Value::Object(fields) => {
            for (k, v) in fields {
                if v.as_str().is_some_and(|s| !s.trim().is_empty()) {
                    out[k.as_str()] = v.clone();
                }
            }
        }
        Value::String(s) if !s.trim().is_empty() => out["message"] = json!(s),
        _ => {}
    }
    out
}

pub fn classify_codex_soft_failure(
    mode: &str,
    response: &Value,
    provider: &str,
    model: &str,
    now: f64,
) -> Option<ClassifiedError> {
    let status = response["status"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mode != "codex_responses" || !matches!(status.as_str(), "failed" | "cancelled") {
        return None;
    }
    let err = codex_soft_failure_error(response);
    let envelope = json!({"message":err["message"],"body":{"error":err}});
    Some(classify_api_error(&envelope, provider, model, now))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        message || "",
    }
}

crate::native::inputs::required! {
    ReplayStats {
        items,
        messages,
    }
}
