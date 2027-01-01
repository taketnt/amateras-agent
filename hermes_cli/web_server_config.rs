use serde_json::{json, Map, Value};
pub fn infer_type(v: &Value) -> &'static str {
    match v {
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::Array(_) => "list",
        Value::Object(_) => "object",
        _ => "string",
    }
}
/// Use only built-in defaults, never the user's live configuration.
pub fn build_schema_from_config(defaults: &Value) -> Value {
    fn visit(v: &Value, prefix: &str, fields: &mut Map<String, Value>) {
        if let Some(map) = v.as_object() {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if path == "_config_version" {
                    continue;
                }
                if v.is_object() {
                    visit(v, &path, fields)
                } else {
                    let category = match prefix.split('.').next().unwrap_or("") {
                        "" => "general",
                        "privacy" => "security",
                        "context" => "agent",
                        "skills" => "agent",
                        "cron" => "agent",
                        "network" => "agent",
                        "models_dev" => "agent",
                        "checkpoints" => "agent",
                        "approvals" => "security",
                        "human_delay" => "display",
                        "dashboard" => "display",
                        "code_execution" => "agent",
                        "prompt_caching" => "agent",
                        "bot_mode" => "agent",
                        "goals" => "agent",
                        "updates" => "general",
                        "onboarding" => "agent",
                        "telegram" => "discord",
                        "mcp" => "agent",
                        "computer_use" => "agent",
                        "plugins" => "agent",
                        "doctor" => "general",
                        "runtime" => "agent",
                        "session" => "general",
                        "connections" => "agent",
                        "auth" => "security",
                        "fallback" => "agent",
                        key => key,
                    };
                    let description = path.replace('.', " → ").replace('_', " ");
                    let mut field =
                        json!({"type":infer_type(v),"description":description,"category":category});
                    if path == "terminal.backend" {
                        field["type"] = json!("select");
                        field["options"] = json!(crate::agent::terminal_env_provider::BUILTINS)
                    }
                    fields.insert(path, field);
                }
            }
        }
    }
    let mut fields = Map::new();
    visit(defaults, "", &mut fields);
    Value::Object(fields)
}
pub fn default_schema() -> Value {
    let mut fields = build_schema_from_config(&super::config_defaults::default_config());
    fields["model_context_length"] = json!({"type":"number","category":"general","description":"Context window size. Set to zero for automatic detection."});
    json!({"fields":fields,"category_order":["general","agent","terminal","display","delegation","memory","compression","security","browser","voice","tts","stt","logging","discord","auxiliary"]})
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        providers,
    }
    Config {
        model,
    }
    SlotCfg {
        base_url,
        model => "",
    }
    DiskCfg {
        model,
    }
}

pub fn matches_aux_task_slots(value: &str) -> bool {
    matches!(
        value,
        "vision"
            | "compression"
            | "approval"
            | "mcp"
            | "title_generation"
            | "review"
            | "voice_chat"
            | "triage_specifier"
            | "kanban_decomposer"
            | "profile_describer"
            | "curator"
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DiskModel {
        default_field ["default"] || "",
        provider || "",
    }
    Parsed {
        enabled,
    }
    Section {
        providers,
    }
    Value {
        command,
        type_field ["type"] || "",
    }
}

crate::native::inputs::required! {
    Entry {
        category,
        key,
    }
    Parsed {
        effort,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        model_context_length ["model_context_length"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        base_url_or_url_or_api ["base_url", "url", "api"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        reasoning_effort || "",
    }
    Cfg {
        memory,
        providers,
    }
    Config {
        model,
    }
    DiskCfg {
        model,
    }
    Entry {
        api,
        base_url,
        key,
        options,
        url,
    }
    Memory {
        provider,
    }
    ModelCfg {
        base_url,
    }
    ModelVal {
        context_length => 0,
        name => "",
    }
    RawEntry {
        key_env || "",
    }
}

crate::native::inputs::edits! {
    Config {
        pop_model_context_length remove ["model_context_length"] => 0,
        pop_model_meta remove ["_model_meta"] => null,
    }
    DiskModel {
        pop_context_length remove ["context_length"] => null,
    }
    SlotCfg {
        pop_base_url remove ["base_url"] => null,
        pop_reasoning_effort remove ["reasoning_effort"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_auxiliary ["auxiliary"],
        set_model ["model"],
    }
    Config {
        set_model ["model"],
        set_model_context_length ["model_context_length"],
    }
    DiskModel {
        set_context_length ["context_length"],
        set_default ["default"],
    }
    Entry {
        set_category ["category"],
    }
    ModelCfg {
        set_key_env ["key_env"],
    }
    Ordered {
        set_model_context_length ["model_context_length"],
    }
    Result {
        set_reasoning_effort ["reasoning_effort"],
    }
    SlotCfg {
        set_base_url ["base_url"],
        set_model ["model"],
        set_provider ["provider"],
        set_reasoning_effort ["reasoning_effort"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_key ["key"] truthy,
    }
}

crate::native::inputs::normalized! {
    DiskModel {
        default_field_strip ["default"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    ProviderEntry {
        base_url_strip ["base_url"] trim true true => "",
    }
    RawEntry {
        key_env_strip ["key_env"] trim true true => "",
    }
    SlotCfg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Value {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}
