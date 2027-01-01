//! A user turn, including all tool follow-ups and retries, shares one speed window.
use serde_json::{json, Value};
use std::time::Instant;
pub fn parse_exact_service_tier(raw: &str) -> Result<&'static str, &'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "normal" | "default" | "standard" | "off" | "none" => Ok(""),
        "fast" | "priority" | "on" => Ok("priority"),
        "ultrafast" | "ultra" => Ok("ultrafast"),
        "auto" => Ok("auto"),
        "cold" => Ok("cold"),
        _ => Err("unknown service tier"),
    }
}
pub fn service_tier_word(tier: &str) -> &str {
    match tier {
        "priority" => "fast",
        "" => "normal",
        s => s,
    }
}
pub fn fast_mode_unprovisioned(status: u16, headers: &Value, request: &Value) -> bool {
    status == 429
        && (request["speed"] == "fast" || request["extra_body"]["speed"] == "fast")
        && [
            "anthropic-fast-input-tokens-limit",
            "anthropic-fast-output-tokens-limit",
        ]
        .iter()
        .any(|key| {
            super::provider_error_resets::header(headers, key)
                .and_then(super::provider_error_resets::number)
                == Some(0.)
        })
}
#[derive(Default)]
pub struct Window {
    opened: Option<Instant>,
    blocked: std::collections::BTreeSet<String>,
}
fn configured_tier(options: &Value) -> Option<&str> {
    options
        .get("service_tier")
        .unwrap_or(&options["config"]["agent"]["service_tier"])
        .as_str()
}
impl Window {
    pub fn begin_turn(&mut self, options: &Value, history: &[Value], now: Instant) {
        let mode = parse_exact_service_tier(configured_tier(options).unwrap_or_default())
            .unwrap_or_default();
        let cold = !history
            .iter()
            .any(|v| matches!(v["role"].as_str(), Some("user" | "assistant" | "tool")));
        self.opened = (mode == "auto" || mode == "cold" && cold).then_some(now)
    }
    pub fn mark_unavailable(&mut self, model: &str) -> bool {
        !model.is_empty() && self.blocked.insert(model.into())
    }
    pub fn apply(&self, options: &Value, now: Instant) -> Value {
        let mut out = options.clone();
        let seconds = options
            .get("fast_auto_seconds")
            .unwrap_or(&options["config"]["agent"]["fast_auto_seconds"]);
        let window = seconds
            .as_f64()
            .or_else(|| seconds.as_str()?.parse().ok())
            .filter(|s| s.is_finite())
            .unwrap_or(60.);
        if self
            .opened
            .is_some_and(|start| now.saturating_duration_since(start).as_secs_f64() < window)
        {
            out["service_tier"] = json!("priority")
        }
        if options["model"]
            .as_str()
            .is_some_and(|s| self.blocked.contains(s))
        {
            out["service_tier"] = Value::Null
        }
        out
    }
}
pub fn project(request: &mut Value, options: &Value) {
    let Some(raw) = configured_tier(options) else {
        return;
    };
    let Ok(tier @ ("priority" | "ultrafast")) = parse_exact_service_tier(raw) else {
        return;
    };
    let advertised = super::codex_service_tiers::advertised_tiers(&options["model_capabilities"]);
    if advertised.is_none() && options["profile"]["supports_fast_mode"] != true {
        return;
    }
    let Some(tier) = super::codex_service_tiers::negotiate_request_tier(tier, advertised.as_ref())
    else {
        return;
    };
    if options["provider"] == "anthropic" {
        if tier == "priority" {
            request["speed"] = json!("fast")
        }
    } else {
        request["service_tier"] = json!(tier)
    }
}

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body || {},
    }
}

pub const DEFAULT_WINDOW_SECONDS: usize = 60;

crate::native::inputs::selectors! {
    @module membership;
    Overrides {
        speed ["speed"],
    }
}

crate::native::inputs::edits! {
    Overrides {
        pop_speed remove ["speed"] => null,
    }
}
