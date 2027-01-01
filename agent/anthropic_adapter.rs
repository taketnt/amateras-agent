//! Native Anthropic JSON request assembly. No SDK installation, network, or authorization.
use super::{
    anthropic_credentials::is_native_anthropic_host,
    anthropic_message_convert::{
        convert_messages_to_anthropic, convert_tools_to_anthropic, normalize_model_name,
    },
    anthropic_thinking_policy::claude_family_version,
};
use serde_json::{json, Value};

const LIMITS: &[(&str, u64)] = &[
    ("claude-fable", 128_000),
    ("claude-sonnet-5", 128_000),
    ("claude-opus-4-8", 128_000),
    ("claude-opus-4-7", 128_000),
    ("claude-opus-4-6", 128_000),
    ("claude-sonnet-4-6", 64_000),
    ("claude-opus-4-5", 64_000),
    ("claude-sonnet-4-5", 64_000),
    ("claude-haiku-4-5", 64_000),
    ("claude-opus-4", 32_000),
    ("claude-sonnet-4", 64_000),
    ("claude-3-7-sonnet", 128_000),
    ("claude-3-5-sonnet", 8_192),
    ("claude-3-5-haiku", 8_192),
    ("claude-3-opus", 4_096),
    ("claude-3-sonnet", 4_096),
    ("claude-3-haiku", 4_096),
];
pub fn max_output(model: &str) -> u64 {
    let name = model.to_ascii_lowercase().replace('.', "-");
    LIMITS
        .iter()
        .filter(|v| name.contains(v.0))
        .max_by_key(|v| v.0.len())
        .map_or(128_000, |v| v.1)
}
pub fn resolve_max_tokens(requested: &Value, model: &str) -> u64 {
    requested
        .as_u64()
        .or_else(|| {
            requested
                .as_f64()
                .filter(|f| f.is_finite())
                .map(|v| v as u64)
        })
        .filter(|v| *v > 0)
        .unwrap_or_else(|| max_output(model))
}
fn has(model: &str, markers: &[&str]) -> bool {
    markers.iter().any(|v| model.contains(*v))
}
fn adaptive(name: &str) -> bool {
    name.contains("claude")
        && !has(
            name,
            &[
                "claude-3",
                "claude-opus-4-0",
                "claude-opus-4-1",
                "claude-sonnet-4-0",
                "claude-opus-4-2025",
                "claude-sonnet-4-2025",
                "claude-opus-4-5",
                "claude-sonnet-4-5",
                "claude-haiku-4-5",
            ],
        )
}
fn no_xhigh(name: &str) -> bool {
    has(name, &["claude-opus-4-6", "claude-sonnet-4-6"])
}
pub fn thinking_kwargs(config: &Value, model: &str, limit: u64) -> Value {
    let name = model.to_ascii_lowercase().replace('.', "-");
    if config["enabled"] == false {
        if name.contains("claude-sonnet-5-5") {
            return json!({"thinking":{"type":"between_tools"}});
        }
        if adaptive(&name)
            && !has(
                &name,
                &[
                    "claude-fable",
                    "claude-mythos",
                    "claude-opus-5-5",
                    "claude-opus-5-6",
                    "claude-sonnet-5-6",
                ],
            )
        {
            return json!({"thinking":{"type":"disabled"}});
        }
        return json!({});
    }
    if name.contains("haiku")
        && !claude_family_version(&name).is_some_and(|(f, v)| f == "haiku" && v >= (5, 5))
    {
        return json!({});
    }
    let effort = config["effort"]
        .as_str()
        .unwrap_or("medium")
        .to_ascii_lowercase();
    if adaptive(&name) {
        let value = match effort.as_str() {
            "persistent" | "ultra" | "max" => "max",
            "xhigh" if no_xhigh(&name) => "max",
            "xhigh" | "high" | "low" => effort.as_str(),
            "minimal" => "low",
            _ => "medium",
        };
        json!({"thinking":{"type":"adaptive","display":"summarized"},"output_config":{"effort":value}})
    } else {
        let budget: u64 = match effort.as_str() {
            "xhigh" => 32000,
            "high" => 16000,
            "low" => 4000,
            _ => 8000,
        };
        json!({"thinking":{"type":"enabled","budget_tokens":budget},"temperature":1,"max_tokens":limit.max(budget+4096)})
    }
}
fn history_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|b| b["text"].as_str().unwrap_or("[non-text content]"))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        _ => v.to_string(),
    }
}
fn history_without_tools(m: &Value) -> Value {
    if m["role"] == "tool" {
        let id = m["tool_call_id"].as_str().unwrap_or_default();
        return json!({"role":"assistant","content":format!("[Tool result {id}]: {}",history_text(&m["content"]))});
    }
    let mut out = m.clone();
    if m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
        let calls = m["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|tc| {
                let f = &tc["function"];
                format!(
                    "  {}({})",
                    f["name"].as_str().unwrap_or("tool"),
                    history_text(&f["arguments"])
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(map) = out.as_object_mut() {
            map.remove("tool_calls");
            map.remove("anthropic_content_blocks");
        }
        let mut text = history_text(&m["content"]);
        if !text.is_empty() {
            text.push('\n');
        }
        out["content"] = json!(format!("{text}[Tool calls:\n{calls}\n]"));
    }
    out
}
pub fn build_anthropic_kwargs(
    model: &str,
    messages: &[Value],
    tools: &[Value],
    options: &Value,
) -> Result<Value, &'static str> {
    let url = options["base_url"].as_str().unwrap_or_default();
    if !is_native_anthropic_host(url) {
        return Err("Native Anthropic endpoint required");
    }
    let choice = options["tool_choice"].as_str().unwrap_or("auto");
    let active = !tools.is_empty() && choice != "none";
    let rewritten;
    let history = if active {
        messages
    } else {
        rewritten = messages
            .iter()
            .map(history_without_tools)
            .collect::<Vec<_>>();
        &rewritten
    };
    let (system, body) = convert_messages_to_anthropic(history, url, model);
    let name = normalize_model_name(model, options["preserve_dots"] == true);
    let mut max = resolve_max_tokens(&options["max_tokens"], &name);
    if let Some(ctx) = options["context_length"]
        .as_u64()
        .filter(|v| *v > 0 && *v < max)
    {
        max = ctx.saturating_sub(1).max(1);
    }
    let mut out = json!({"model":name,"messages":body,"max_tokens":max});
    if let Some(sys) = system.filter(|v| !v.is_null() && v != "") {
        out["system"] = sys;
    }
    if active {
        out["tools"] = Value::Array(convert_tools_to_anthropic(tools));
        out["tool_choice"] = match choice {
            "auto" => json!({"type":"auto"}),
            "required" => json!({"type":"any"}),
            _ => json!({"type":"tool","name":choice}),
        };
    }
    let config = &options["reasoning_config"];
    if config.as_object().is_some_and(|v| !v.is_empty()) {
        if let (Some(dest), Value::Object(fields)) =
            (out.as_object_mut(), thinking_kwargs(config, &name, max))
        {
            dest.extend(fields);
        }
    }
    let normalized = name.to_ascii_lowercase().replace('.', "-");
    if adaptive(&normalized) && !no_xhigh(&normalized) {
        if let Some(map) = out.as_object_mut() {
            for key in ["temperature", "top_p", "top_k"] {
                map.remove(key);
            }
        }
    }
    let fast = normalized
        .rsplit_once('-')
        .filter(|(_, v)| v.len() == 8 && v.bytes().all(|c| c.is_ascii_digit()))
        .map_or(normalized.as_str(), |(m, _)| m);
    if options["fast_mode"] == true
        && matches!(
            fast,
            "claude-opus-4-8"
                | "claude-opus-5"
                | "claude-opus-5-5"
                | "claude-fable-5-2"
                | "claude-mythos-5-2"
        )
    {
        out["extra_body"] = json!({"speed":"fast"});
        out["extra_headers"] = json!({"anthropic-beta":"interleaved-thinking-2025-05-14,fine-grained-tool-streaming-2025-05-14,fast-mode-2026-02-01"});
    }
    Ok(out)
}
pub fn sanitize_anthropic_kwargs(kwargs: &mut Value) {
    if let Some(map) = kwargs.as_object_mut() {
        for key in ["instructions", "input", "store", "parallel_tool_calls"] {
            map.remove(key);
        }
    }
}
pub fn buffer_anthropic_tool_input(kwargs: &mut Value, url: &str) {
    if !is_native_anthropic_host(url) {
        return;
    }
    if let Some(tools) = kwargs.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools.iter_mut().filter(|v| v.is_object()) {
            tool["eager_input_streaming"] = Value::Bool(false);
        }
    }
}
pub fn normalize_stream_usage(events: &mut Vec<Value>) {
    let mut output = 0;
    let mut end = events.len();
    for (i, event) in events.iter_mut().enumerate() {
        if event["type"] == "message_start" && event["message"].is_object() {
            if event["message"]["usage"].is_null() {
                event["message"]["usage"] = json!({"input_tokens":0,"output_tokens":0});
            }
            output = event["message"]["usage"]["output_tokens"]
                .as_u64()
                .unwrap_or_default();
        } else if event["type"] == "message_delta" && event["usage"].is_null() {
            event["usage"] = json!({"output_tokens":output});
        } else if event["type"] == "message_stop" {
            end = i + 1;
            break;
        }
    }
    events.truncate(end);
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
        effort => "medium",
    }
}

pub const ORDERED_CLAUDE_CODE_PREFIXES: &[&str] = &[
    "~/.local/bin",
    "~/.claude/local",
    "~/bin",
    "~/.npm-global/bin",
    "~/.bun/bin",
    "~/.volta/bin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "~/.local/share/mise/command-wrappers/bin",
    "~/.local/share/mise/shims",
    "~/.asdf/shims",
    "~/.nix-profile/bin",
];

pub const ORDERED_CLAUDE_CODE_NAMES: &[&str] = &["claude", "claude-code"];

crate::native::inputs::fields! {
    ApiKwargs {
        tools,
    }
    Kwargs {
        base_url,
    }
    Msg {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        text => "",
        type_field ["type"],
    }
    Tool {
        description,
        name,
    }
}

pub const ANTHROPIC_DEFAULT_OUTPUT_LIMIT: usize = 128_000;
pub const POST_STOP_EOF_DRAIN_SECONDS: f64 = 0.05;

crate::native::inputs::required! {
    Block {
        name,
    }
    Hooks {
        request,
    }
    Kwargs {
        base_url,
        timeout,
    }
    Tool {
        description,
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Block {
        name ["name"],
    }
    ErrLower {
        invokemodelwithresponsestream ["invokemodelwithresponsestream"],
        stream ["stream"],
    }
    Kwargs {
        default_query ["default_query"],
        http_client ["http_client"],
    }
    Normalized {
        api_version ["api-version"],
    }
    Tool {
        name ["name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ReasoningConfig {
        effort => "medium",
        enabled,
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_tools remove ["tools"] => null,
        setdefault_extra_body insert ["extra_body"] => {},
    }
}

crate::native::inputs::assign! {
    Block {
        set_name ["name"],
        set_text ["text"],
    }
    Kwargs {
        set_base_url ["base_url"],
        set_default_query ["default_query"],
        set_http_client ["http_client"],
        set_system ["system"],
        set_tool_choice ["tool_choice"],
        set_tools ["tools"],
    }
    Merged {
        set_x_api_key ["X-Api-Key"],
    }
    Tool {
        set_description ["description"],
        set_eager_input_streaming ["eager_input_streaming"] => false,
        set_name ["name"],
    }
}

crate::native::inputs::checks! {
    Block {
        type_is_text ["type"] eq => "text",
        type_is_tool_use ["type"] eq => "tool_use",
    }
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    ReasoningConfig {
        effort_lower ["effort"] lower true false => "medium",
    }
}
