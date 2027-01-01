//! Prepare advisor results for a host-supplied aggregator. No calls or trace uploads.
use super::{moa_accounting::Spend, moa_trace::slot_metrics, redact::Policy};
use crate::hermes_cli::moa_config::Privacy;
use serde_json::Value;
pub struct Reference<'a> {
    pub label: &'a str,
    pub text: &'a str,
    pub usage: &'a Value,
}
pub struct Guidance {
    pub prompt: String,
    pub metrics: Vec<Value>,
    pub spend: Spend,
    pub all_failed: bool,
}
pub fn guidance_inputs(
    outputs: &[Reference<'_>],
    privacy: Privacy,
    silent: bool,
    policy: &Policy,
) -> Guidance {
    let mut good = Vec::new();
    let mut failed = Vec::new();
    let mut metrics = Vec::new();
    let mut spend = Spend::default();
    for reference in outputs {
        let Reference { label, text, usage } = *reference;
        spend.record(usage);
        let displayed = if privacy == Privacy::Off {
            text.into()
        } else {
            redact_reference_text(policy, text)
        };
        metrics.push(slot_metrics(label, usage, Some(&displayed)));
        let prefix = text.trim_start().to_ascii_lowercase();
        if prefix.starts_with("[failed:") || prefix.starts_with("[skipped:") {
            failed.push(label);
            continue;
        }
        let body = if privacy == Privacy::Full {
            &displayed
        } else {
            text
        };
        good.push(format!("Reference {} — {label}:\n{body}", good.len() + 1));
    }
    let all_failed = !outputs.is_empty() && good.is_empty();
    if !silent && !failed.is_empty() {
        good.push(format!(
            "[Reference models unavailable: {}]",
            failed.join(", ")
        ))
    }
    Guidance {
        prompt: good.join("\n\n"),
        metrics,
        spend,
        all_failed,
    }
}
fn redact_reference_text(policy: &Policy, text: &str) -> String {
    use regex_lite::Regex;
    use std::sync::LazyLock;
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b").expect("email")
    });
    static PHONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\+?[0-9][0-9(). -]{7,}[0-9]").expect("phone"));
    let masked = policy.text(text);
    let clean = EMAIL.replace_all(&masked, "[redacted email]");
    PHONE.replace_all(&clean, "[redacted phone]").into_owned()
}

crate::hermes_cli::config::readers! {
    MoaCfg {
        presets,
        default_preset,
    }
}

crate::native::records::snapshot! {
    pub struct RefAccounting {
        usage: serde_json::Value,
        cost_usd: serde_json::Value => null,
        cost_status: Option<String> => null,
        cost_source: Option<String> => null,
        messages: serde_json::Value => null,
        output: Option<String> => null,
        model: Option<String> => null,
        provider: Option<String> => null,
        temperature: serde_json::Value => null,
    }
}

crate::native::patterns::compiled!(
    MOA_EMAIL_PATTERN,
    r#"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b"#
);

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body,
        max_tokens,
        messages || [],
        stream,
        stream_options,
        temperature,
        timeout,
        tools,
    }
    Message {
        content,
    }
    Msg {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text || "",
        type_field ["type"] => "text",
    }
}

pub const RUNTIME_CACHE_TTL_SECONDS: f64 = 300.0;
pub const MAX_REFERENCE_WORKERS: usize = 8;
pub const REFERENCE_TOOL_RESULT_BUDGET: usize = 4000;
pub const REFERENCE_DEFAULT_OUTPUT_RESERVE: usize = 8192;
pub const REFERENCE_TRIM_SAFETY_FRACTION: f64 = 0.10;
pub const REFERENCE_POLL_INTERVAL_S: f64 = 5.0;
pub const REFERENCE_INTERRUPT_SETTLE_S: f64 = 0.05;

crate::native::inputs::fields! {
    @module runtime_inputs;
    AggRuntime {
        api_mode || "",
        base_url || "",
        model || "",
        provider || "",
    }
    Last {
        content,
        role,
    }
    MoaCfg {
        default_preset || "default",
        presets || {},
    }
    Overrides {
        extra_body,
    }
    Raw {
        privacy_filter,
    }
    Runtime {
        cache_disabled ["_cache_disabled"],
        model || "",
    }
    Slot {
        enabled => true,
    }
}

crate::native::inputs::required! {
    ApiKwargs {
        timeout,
    }
    Prepared {
        aggregator,
        aggregator_temperature,
        messages,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Pending {
        aggregator_input_messages ["aggregator_input_messages"],
    }
    Runtime {
        cache_disabled ["_cache_disabled"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aggregator {
        model || "",
        provider,
    }
    AggSlot {
        model,
        provider,
    }
    Pending {
        aggregator_input_messages,
        aggregator_label => "",
        aggregator_output,
        aggregator_slot || {},
        aggregator_streamed,
        aggregator_temperature,
        preset => "",
        reference_outputs => [],
    }
    Prepared {
        guidance,
    }
    Preset {
        aggregator || {},
        degraded_reference_policy || "loud",
        enabled => true,
        fanout || "user_turn",
        reference_models || [],
        reference_timeout,
    }
    Rt {
        base_url || "",
        request_overrides,
    }
}

crate::native::inputs::edits! {
    AggRuntime {
        pop_extra_body remove ["extra_body"] => null,
    }
    ApiKwargs {
        pop_moa_prepare_only remove ["_moa_prepare_only"] => false,
        pop_moa_prepared_request remove ["_moa_prepared_request"] => null,
    }
}

crate::native::inputs::assign! {
    Out {
        set_extra_body ["extra_body"],
    }
    StreamKwargs {
        set_timeout ["timeout"],
    }
    Trace {
        set_aggregator_input_messages ["aggregator_input_messages"],
        set_aggregator_label ["aggregator_label"],
        set_aggregator_output ["aggregator_output"],
        set_aggregator_streamed ["aggregator_streamed"],
    }
}

crate::native::inputs::checks! {
    Aggregator {
        provider_is_moa ["provider"] eq => "moa",
    }
    ApiKwargs {
        has_stream ["stream"] truthy,
        temperature_is_not_null ["temperature"] ne => null,
        timeout_is_not_null ["timeout"] ne => null,
    }
    Last {
        role_is_not_user ["role"] ne => "user",
    }
    Pending {
        has_aggregator_streamed ["aggregator_streamed"] truthy,
    }
    Slot {
        provider_is_moa ["provider"] eq => "moa",
    }
}

crate::native::inputs::normalized! {
    Preset {
        fanout_strip_lower ["fanout"] trim_lower true true => "user_turn",
    }
    Slot {
        reasoning_effort_strip ["reasoning_effort"] trim true true => "",
    }
}
