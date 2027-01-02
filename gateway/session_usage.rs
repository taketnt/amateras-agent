//! Session token and context counters. No account lookups.
use crate::persistence::sqlite::conversation::_store::sessions::get_session;
use rusqlite::Connection;
use serde_json::{json, Value};

pub const TURN_BASE_ATTR: &str = "_viewer_turn_output_base";
fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or_default()
}
fn finite(v: f64) -> Option<f64> {
    (v > 0. && v < 1e6).then(|| (v * 100.).round_ties_even() / 100.)
}
pub fn stored_stats(row: &Value) -> Value {
    let mut out =
        json!({"model":row["model"].as_str().unwrap_or(""),"api_calls":n(row,"api_call_count")});
    for k in [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
    ] {
        out[k] = json!(n(row, k));
    }
    let input = n(row, "input_tokens");
    out["prompt_tokens"] = json!(input
        .saturating_add(n(row, "cache_read_tokens"))
        .saturating_add(n(row, "cache_write_tokens")));
    out["completion_tokens"] = json!(n(row, "output_tokens"));
    out["total_tokens"] = json!(input.saturating_add(n(row, "output_tokens")));
    out
}

pub fn usage_stats(agent: &Value, active_subagents: usize, anchored: Option<i64>) -> Value {
    let mut out = json!({});
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "reasoning_tokens",
        "api_calls",
    ] {
        out[key] = json!(n(agent, &format!("session_{key}")));
    }
    let compressor = &agent["context_compressor"];
    let last = compressor["display_prompt_tokens"]
        .as_i64()
        .unwrap_or_else(|| n(compressor, "last_prompt_tokens"));
    let max = n(compressor, "context_length").max(0);
    let tokens = anchored.filter(|v| *v > 0).unwrap_or(last);
    out["last_prompt_tokens"] = json!(last);
    out["context_tokens"] = json!(if max > 0 { tokens.min(max) } else { tokens });
    out["context_length"] = json!((max > 0).then_some(max));
    out["config_context_length"] = compressor["_config_context_length"].clone();
    out["context_source"] = compressor["context_source"].clone();
    out["compression_count"] = json!(n(compressor, "compression_count"));
    let mut latency = None;
    let mut tps = None;
    if let (Some(l), Some(o)) = (
        agent["_api_latency_history"].as_array(),
        agent["_api_output_history"].as_array(),
    ) {
        let count = l.len().min(o.len());
        let sum = |a: &Vec<Value>| {
            a.iter()
                .rev()
                .take(count)
                .map(Value::as_f64)
                .sum::<Option<f64>>()
        };
        if let (Some(total), Some(output)) = (sum(l), sum(o)) {
            if count > 0 {
                latency = finite(total / count as f64);
            }
            if total > 0. {
                tps = finite(output / total);
            }
        }
    }
    out["avg_latency_s"] = json!(latency);
    out["tokens_per_s"] = json!(tps);
    out["last_turn_tokens"] = json!(agent[TURN_BASE_ATTR]
        .as_i64()
        .map(|base| n(&out, "output_tokens").saturating_sub(base).max(0))
        .unwrap_or(0));
    out["rate_limit"] = agent["rate_limit"].clone();
    out["active_subagents"] = json!(active_subagents);
    let model = agent["model"].as_str().unwrap_or("");
    out["model"] = json!(model);
    out["provider"] = json!(agent["provider"].as_str().unwrap_or(""));
    out["fallback_model"] =
        json!((agent["_fallback_activated"] == true && !model.is_empty()).then_some(model));
    out
}

pub fn tui_usage(stats: &Value) -> Value {
    let count = |key: &str| n(stats, key);
    let fallback = |a: &str, b: &str| if count(a) != 0 { count(a) } else { count(b) };
    let mut usage = json!({"model":stats["model"].as_str().unwrap_or(""),"input":fallback("input_tokens","prompt_tokens"),
        "output":fallback("output_tokens","completion_tokens"),"reasoning":count("reasoning_tokens"),
        "prompt":count("prompt_tokens"),"completion":count("completion_tokens"),"total":count("total_tokens"),"calls":count("api_calls")});
    let percent =
        |v: i64, max: i64| ((v as f64 / max as f64 * 100.).round_ties_even() as i64).clamp(0, 100);
    let (used, max) = (count("last_prompt_tokens"), count("context_length"));
    if used > 0 && max > 0 {
        let source = stats["context_source"].as_str().unwrap_or("provider_usage");
        usage["context_used"] = json!(used.min(max));
        usage["context_max"] = json!(max);
        usage["context_percent"] = json!(percent(used, max));
        usage["context_source"] = json!(source);
        usage["context_estimated"] = json!(source != "provider_usage");
    }
    if !stats["context_source"].is_null() {
        usage["compressions"] = json!(count("compression_count"));
    }
    if count("prompt_tokens") > 0 && count("cache_read_tokens") > 0 {
        usage["cache_hit_pct"] = json!(percent(count("cache_read_tokens"), count("prompt_tokens")));
    }
    for (k, src) in [
        ("avg_latency_s", "avg_latency_s"),
        ("avg_tps", "tokens_per_s"),
    ] {
        if let Some(value) = stats[src].as_f64() {
            usage[k] = json!((value * 10.).round_ties_even() / 10.);
        }
    }
    for (k, src) in [
        ("active_subagents", "active_subagents"),
        ("cache_warm_until", "prompt_cache_warm_until"),
        ("cache_miss", "prompt_cache_miss"),
    ] {
        if !stats[src].is_null() {
            usage[k] = stats[src].clone();
        }
    }
    usage
}
pub fn usage_frame(stats: &Value) -> Value {
    let mut out = stats.clone();
    if out.is_object() {
        out["usage"] = tui_usage(stats);
    }
    out
}
pub fn snapshot_usage(
    db: &Connection,
    sid: &str,
    live: Option<&Value>,
) -> rusqlite::Result<Option<Value>> {
    if let Some(stats) = live {
        return Ok(Some(usage_frame(stats)));
    }
    Ok(get_session(db, sid)?.map(|r| usage_frame(&stored_stats(&r))))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        api_call_count || 0,
        model || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        base_url || "",
        provider || "",
    }
    Stats {
        active_subagents,
        api_calls || 0,
        compression_count || 0,
        context_length || 0,
        model || "",
        plan_gauge,
        prompt_cache_miss,
        prompt_cache_warm_until,
    }
}

crate::native::inputs::required! {
    Counts {
        cache_read_tokens,
        cache_write_tokens,
        input_tokens,
    }
    Fields {
        gauges,
    }
    Record {
        mark,
        stats,
    }
    Stats {
        active_subagents,
        output_tokens,
        plan_gauge,
        prompt_cache_miss,
        prompt_cache_warm_until,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Stats {
        input_tokens_or_prompt_tokens ["input_tokens", "prompt_tokens"],
        output_tokens_or_completion_tokens ["output_tokens", "completion_tokens"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Stats {
        cache_read_tokens || 0,
        input_tokens,
        last_prompt_tokens || 0,
        prompt_tokens || 0,
    }
}

crate::native::inputs::assign! {
    Captured {
        set_session_usage ["session_usage"],
    }
    Extras {
        set_cache_miss ["cache_miss"],
        set_cache_warm_until ["cache_warm_until"],
        set_plan_gauge ["plan_gauge"],
    }
    Frame {
        set_context_length ["context_length"],
    }
    Result {
        set_compression_count ["compression_count"],
        set_prompt_cache_miss ["prompt_cache_miss"],
        set_prompt_cache_warm_until ["prompt_cache_warm_until"],
    }
    Stats {
        set_plan_gauge ["plan_gauge"],
        set_prompt_cache_miss ["prompt_cache_miss"],
        set_prompt_cache_warm_until ["prompt_cache_warm_until"],
    }
    Usage {
        set_active_subagents ["active_subagents"],
        set_cache_hit_pct ["cache_hit_pct"],
        set_cache_miss ["cache_miss"],
        set_cache_warm_until ["cache_warm_until"],
        set_compressions ["compressions"],
        set_plan_gauge ["plan_gauge"],
    }
}

crate::native::inputs::checks! {
    Stats {
        context_source_is_not_null ["context_source"] ne => null,
    }
}

/// Public inputs for the same stats projection used by live usage frames.
/// No credential or provider lookup is performed during an inspection.
#[derive(Default)]
pub struct UsageReading {
    pub agent: Option<Value>,
    pub active_subagents: usize,
    pub anchored_tokens: Option<i64>,
    pub carried_compressions: u64,
    pub warm_until: Option<f64>,
}

pub fn inspection_stats(row: &Value, reading: &UsageReading) -> Value {
    let mut stats = usage_stats(
        reading.agent.as_ref().unwrap_or(&Value::Null),
        reading.active_subagents,
        reading.anchored_tokens,
    );
    if reading.agent.is_none() {
        let stored = stored_stats(row);
        for (key, value) in stored.as_object().expect("stored counters") {
            stats[key] = value.clone();
        }
        if let Some(warm) = reading.warm_until.filter(|v| v.is_finite() && *v > 0.) {
            stats["prompt_cache_warm_until"] = json!(warm);
        }
    }
    // Never expose arbitrary headers or provider payloads from the agent.
    let mut limits = json!({});
    for key in [
        "limit",
        "remaining",
        "reset",
        "requests_limit",
        "requests_remaining",
        "tokens_limit",
        "tokens_remaining",
    ] {
        if stats["rate_limit"][key].is_number() {
            limits[key] = stats["rate_limit"][key].clone();
        }
    }
    stats["rate_limit"] = if limits.as_object().is_some_and(|m| !m.is_empty()) {
        limits
    } else {
        Value::Null
    };
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "api_calls",
        "context_tokens",
        "last_prompt_tokens",
        "last_turn_tokens",
    ] {
        stats[key] = json!(n(&stats, key).max(0));
    }
    stats["compression_count"] = json!(reading
        .carried_compressions
        .max(stats["compression_count"].as_u64().unwrap_or(0)));
    stats
}
