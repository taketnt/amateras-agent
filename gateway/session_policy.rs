//! Frozen launch policy. Host-side secret resolution stays outside the serializable policy.
use serde_json::{json, Value};
use std::path::Path;

pub type PolicyResult<T> = Result<T, &'static str>;
pub const EDIT_APPROVAL_POLICIES: [&str; 3] = ["ask", "workspace_session", "session"];
pub const FOLLOW_MODEL_SECTIONS: [&str; 6] = [
    "model",
    "providers",
    "custom_providers",
    "fallback_providers",
    "fallback_model",
    "model_aliases",
];
pub fn surface(label: &str) -> Option<&'static str> {
    match label {
        "cli" | "tool" | "oneshot" => Some("cli"),
        "gui" => Some("desktop"),
        "acp" => Some("acp"),
        "tui" => Some("tui"),
        _ => None,
    }
}
pub fn created_surface(label: &str) -> Option<&str> {
    match label {
        "" | "unknown" | "local" => None,
        "gui" => Some("desktop"),
        v => Some(v),
    }
}
pub fn session_pinned(config: &Value, field: &str, launched: bool) -> bool {
    config["session_pins"][field].as_bool().unwrap_or(launched)
}
pub(crate) fn ensure_section<'a>(config: &'a mut Value, key: &str) -> PolicyResult<&'a mut Value> {
    if !config.is_object() {
        return Err("invalid_params");
    }
    if config[key].is_null() {
        config[key] = json!({});
    }
    if !config[key].is_object() {
        return Err("invalid_params");
    }
    Ok(&mut config[key])
}
pub fn pin_reasoning_effort(config: &mut Value, effort: &str, session: bool) -> PolicyResult<()> {
    if !matches!(
        effort.trim().to_ascii_lowercase().as_str(),
        "none"
            | "false"
            | "disabled"
            | "minimal"
            | "low"
            | "medium"
            | "high"
            | "xhigh"
            | "max"
            | "ultra"
            | "persistent"
            | "auto"
    ) {
        return Err("invalid_params");
    }
    let agent = ensure_section(config, "agent")?;
    agent["reasoning_effort"] = json!(effort);
    agent.as_object_mut().unwrap().remove("reasoning_overrides");
    if session {
        ensure_section(config, "session_pins")?["reasoning"] = json!(true);
    }
    Ok(())
}
pub fn unpin_reasoning(config: &mut Value, profile: &Value) -> PolicyResult<()> {
    let agent = ensure_section(config, "agent")?;
    for k in ["reasoning_effort", "reasoning_overrides"] {
        if let Some(v) = profile["agent"].get(k) {
            agent[k] = v.clone();
        } else {
            agent.as_object_mut().unwrap().remove(k);
        }
    }
    ensure_section(config, "session_pins")?["reasoning"] = json!(false);
    Ok(())
}
pub fn profile_target(config: &Value) -> (&str, &str) {
    let m = &config["model"];
    let name = m["default"]
        .as_str()
        .or_else(|| m.as_str())
        .unwrap_or("")
        .trim();
    let p = m["provider"].as_str().unwrap_or("").trim();
    (
        name,
        if p.eq_ignore_ascii_case("auto") {
            ""
        } else {
            p
        },
    )
}
pub fn present_sections(config: &Value) -> Value {
    let mut out = config.clone();
    let Some(obj) = out.as_object_mut() else {
        return json!({});
    };
    obj.retain(|_, v| !v.is_null());
    if let Some(model) = out["model"].as_str() {
        out["model"] = if model.trim().is_empty() {
            json!({})
        } else {
            json!({"default":model})
        };
    }
    out
}
pub(crate) fn sanitized(v: &Value) -> Value {
    match v {
        Value::Array(items) => Value::Array(items.iter().map(sanitized).collect()),
        Value::Object(obj) => Value::Object(
            obj.iter()
                .filter(|(k, _)| {
                    let key = k.to_ascii_lowercase();
                    !matches!(
                        key.as_str(),
                        "api"
                            | "api_key"
                            | "api_key_from"
                            | "password"
                            | "authorization"
                            | "headers"
                            | "cookie"
                            | "private_key"
                            | "token"
                            | "secret"
                            | "credentials"
                            | "env"
                            | "secrets"
                            | "client_env"
                    ) && !key.ends_with("_secret")
                        && !key.ends_with("_token")
                        && !key.ends_with("_api_key")
                })
                .map(|(k, v)| (k.clone(), sanitized(v)))
                .collect(),
        ),
        _ => v.clone(),
    }
}
pub fn decode(policy: &Value, key: &str) -> PolicyResult<Value> {
    let v: Value = serde_json::from_str(policy[key].as_str().ok_or("invalid_params")?)
        .map_err(|_| "invalid_params")?;
    if !v.is_object() {
        return Err("invalid_params");
    }
    Ok(sanitized(&v))
}
pub fn follows_profile(policy: &Value) -> bool {
    policy["ignore_user_config"] != true
        && (decode(policy, "request_json").is_ok_and(|v| v["follow_profile_config"] == true)
            || decode(policy, "config_json").is_ok_and(|v| v["follow_adopted"] == true))
}
pub fn restore_policy(data: &Value) -> PolicyResult<Value> {
    let label = data["source"].as_str().ok_or("invalid_params")?;
    if data["platform"].as_str() != Some(surface(label).ok_or("invalid_params")?)
        || !data["cwd"]
            .as_str()
            .is_some_and(|s| Path::new(s).is_absolute())
        || !(data["model"].is_null()
            || data["model"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() || s.is_empty()))
        || !data["toolsets"]
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
        || ["safe_mode", "ignore_user_config", "coding_posture"]
            .iter()
            .any(|k| data.get(*k).is_some_and(|v| !v.is_boolean()))
        || data.get("edit_approval_policy").is_some_and(|v| {
            !v.as_str()
                .is_some_and(|s| EDIT_APPROVAL_POLICIES.contains(&s))
        })
    {
        return Err("invalid_params");
    }
    let mut policy = sanitized(data);
    for key in ["terminal_json", "config_json", "request_json"] {
        policy[key] = json!(decode(data, key)?.to_string());
    }
    for k in ["credential_ref", "config_secret_ref", "client_env_json"] {
        policy[k] = Value::Null;
    }
    Ok(policy)
}
pub fn build_policy(
    params: &Value,
    profile: &Value,
    cwd: &Path,
    terminal: &Value,
    resolve_tools: impl FnOnce(&Value, &Value, bool) -> PolicyResult<Vec<String>>,
) -> PolicyResult<Value> {
    let obj = params.as_object().ok_or("invalid_params")?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "request_id"
                | "source"
                | "cwd"
                | "model"
                | "toolsets"
                | "provider"
                | "base_url"
                | "reasoning"
                | "max_turns"
                | "safe_mode"
                | "ignore_user_config"
                | "skills"
                | "checkpoints"
                | "pass_session_id"
                | "follow_profile_config"
                | "service_tier"
                | "cwd_explicit"
                | "run_budget"
                | "verbose"
                | "row_cwd"
                | "project_id"
                | "client"
        )
    }) {
        return Err("invalid_params");
    }
    let source = match obj.get("source") {
        Some(v) => v.as_str().ok_or("invalid_params")?,
        None => "cli",
    };
    let platform = surface(source).ok_or("invalid_params")?;
    for k in [
        "safe_mode",
        "ignore_user_config",
        "checkpoints",
        "follow_profile_config",
        "pass_session_id",
        "cwd_explicit",
        "verbose",
    ] {
        if obj.get(k).is_some_and(|v| !v.is_boolean()) {
            return Err("invalid_params");
        }
    }
    let safe = params["safe_mode"] == true;
    let ignored = safe || params["ignore_user_config"] == true;
    let cwd = match obj.get("cwd") {
        Some(v) => Path::new(v.as_str().ok_or("invalid_params")?),
        None => cwd,
    };
    if !cwd.is_absolute()
        || !cwd.is_dir()
        || obj
            .get("max_turns")
            .is_some_and(|v| v.as_u64().is_none_or(|n| n == 0))
        || obj
            .get("toolsets")
            .is_some_and(|v| !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
    {
        return Err("invalid_params");
    }
    let mut config = if ignored {
        json!({})
    } else {
        sanitized(&present_sections(profile))
    };
    for (k, field) in [
        ("model", "default"),
        ("provider", "provider"),
        ("base_url", "base_url"),
    ] {
        if let Some(v) = obj.get(k) {
            let text = v
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("invalid_params")?;
            if k == "base_url"
                && (!(text.starts_with("https://") || text.starts_with("http://"))
                    || text.contains(['@', '?', '#']))
            {
                return Err("invalid_params");
            }
            ensure_section(&mut config, "model")?[field] = v.clone();
        }
    }
    if let Some(e) = obj.get("reasoning") {
        pin_reasoning_effort(&mut config, e.as_str().ok_or("invalid_params")?, false)?;
    }
    for k in ["max_turns", "service_tier"] {
        if let Some(v) = obj.get(k) {
            ensure_section(&mut config, "agent")?[k] = v.clone();
        }
    }
    let mut tools = resolve_tools(params, &config, safe)?;
    if !obj.contains_key("toolsets") && matches!(source, "tui" | "gui") {
        use crate::tools::toolsets::{strings, CLIENT_SURFACE_TOOLSETS};
        let disabled = strings(&config["agent"]["disabled_toolsets"]);
        for group in CLIENT_SURFACE_TOOLSETS {
            if source != "gui" && group != "project" {
                continue;
            }
            if group != "desktop_ui" && disabled.contains(group) {
                tools.retain(|t| t != group);
            } else {
                tools.push(group.into());
            }
        }
    }
    tools.sort();
    tools.dedup();
    let mut request = sanitized(params);
    request.as_object_mut().unwrap().remove("request_id");
    request["source"] = json!(source);
    let mut term = if ignored {
        json!({})
    } else {
        sanitized(terminal)
    };
    if !term.is_object() {
        return Err("invalid_params");
    }
    term["TERMINAL_CWD"] = json!(cwd);
    restore_policy(
        &json!({"source":source,"platform":platform,"cwd":cwd,"model":params["model"],"toolsets":tools,
        "config_json":config.to_string(),"request_json":request.to_string(),"terminal_json":term.to_string(),
        "safe_mode":safe,"ignore_user_config":ignored,"coding_posture":false,"edit_approval_policy":"ask"}),
    )
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        model_api_key_from ["model", "api_key_from"],
        agent_service_tier ["agent", "service_tier"],
        agent,
        checkpoints,
        mcp_servers,
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
    }
    Cfg {
        agent => {},
        max_turns,
        gateway => {},
    }
}

pub const ORDERED_SELECTION_KEYS: &[&str] = &[
    "default",
    "provider",
    "base_url",
    "api_mode",
    "selection_profile",
    "api_key_from",
    "key_env",
    "api_key_env",
];

pub const ORDERED_FOLLOW_AGENT_KEYS: &[&str] = &[
    "reasoning_effort",
    "reasoning_overrides",
    "service_tier",
    "disabled_toolsets",
    "coding_context",
];

crate::native::inputs::fields! {
    Params {
        base_url,
        checkpoints,
        cwd_explicit,
        editor,
        follow_profile_config,
        ignore_user_config => false,
        project_id,
        provider,
        row_cwd,
        safe_mode => false,
        skills => [],
        source => "cli",
        toolsets,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        api_mode,
        base_url,
        default_field ["default"],
        model,
    }
    Model {
        default_field ["default"] || "",
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        cwd,
        cwd_source,
    }
    Override {
        effort,
        enabled,
    }
    Profile {
        agent,
    }
    Section {
        enabled => false,
    }
}

crate::native::inputs::required! {
    Config {
        agent,
        model,
    }
    Entry {
        path,
    }
    Params {
        base_url,
        client,
        client_env,
        cwd,
        max_turns,
        provider,
        reasoning,
        run_budget,
        service_tier,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Current {
        workspace_key ["workspace_key"],
    }
    Explicit {
        desktop_ui ["desktop_ui"],
    }
    Params {
        base_url ["base_url"],
        client ["client"],
        client_env ["client_env"],
        cwd ["cwd"],
        max_turns ["max_turns"],
        model ["model"],
        project_id ["project_id"],
        provider ["provider"],
        reasoning ["reasoning"],
        row_cwd ["row_cwd"],
        run_budget ["run_budget"],
        service_tier ["service_tier"],
        skills ["skills"],
        toolsets ["toolsets"],
    }
    Request {
        reasoning ["reasoning"],
        service_tier ["service_tier"],
        toolsets ["toolsets"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Block {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agent {
        reasoning_overrides,
    }
    Bound {
        model,
    }
    Cfg {
        agent => {},
        gateway => {},
        max_turns,
    }
    Config {
        checkpoints,
        mcp_servers,
    }
    Frozen {
        selection_profile,
    }
    Kanban {
        accept_hooks,
    }
    Live {
        agent || {},
    }
    Terminal {
        terminal_cwd ["TERMINAL_CWD"],
        terminal_docker_mount_cwd_to_workspace ["TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE"] || "",
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_agent insert ["agent"] => {},
        setdefault_model insert ["model"] => {},
        setdefault_platform_toolsets insert ["platform_toolsets"] => {},
    }
    Request {
        setdefault_source insert ["source"] => "cli",
    }
}

crate::native::inputs::assign! {
    Config {
        set_checkpoints ["checkpoints"],
        set_model ["model"],
    }
    Result {
        set_error_surface ["error_surface"],
    }
    Terminal {
        set_terminal_cwd ["TERMINAL_CWD"],
    }
}

crate::native::inputs::checks! {
    Current {
        cwd_source_is_session ["cwd_source"] eq => "session",
    }
    Kanban {
        accept_hooks_is_true ["accept_hooks"] eq => true,
    }
    Params {
        cwd_explicit_is_false ["cwd_explicit"] eq => false,
        cwd_explicit_is_true ["cwd_explicit"] eq => true,
        follow_profile_config_is_true ["follow_profile_config"] eq => true,
        has_checkpoints ["checkpoints"] truthy,
    }
}

crate::native::inputs::normalized! {
    Block {
        provider_strip ["provider"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
    Model {
        default_field_strip ["default"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Terminal {
        terminal_docker_mount_cwd_to_workspace_strip_lower ["TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE"] trim_lower true true => "",
    }
}
