//! Local delegation limits and route selection. No credentials or implicit approvals.
use serde_json::{json, Value};
pub const MAX_DEPTH: usize = 1;
pub const DEFAULT_MAX_CONCURRENT_CHILDREN: usize = 10;
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_iterations: usize,
    pub oneshot_max_children: usize,
    pub prefix_stagger_seconds: f64,
    pub max_concurrent_children: usize,
    pub independent_completions: bool,
    pub worktree_isolation: bool,
    pub child_timeout_seconds: Option<f64>,
    pub max_spawn_depth: usize,
    pub orchestrator_enabled: bool,
    pub inherit_mcp_toolsets: bool,
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}
fn flag(v: &Value, default: bool) -> bool {
    if v.is_null() {
        return default;
    }
    v.as_bool().unwrap_or_else(|| {
        v == 1
            || matches!(
                v.as_str()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "1" | "true" | "yes" | "on"
            )
    })
}
impl Limits {
    pub fn parse(cfg: &Value, default_iterations: usize) -> Result<Self, &'static str> {
        if !cfg.is_object() {
            return Err("delegation configuration unavailable");
        }
        let limit = |k: &str, default: usize, min: usize| -> Result<usize, &'static str> {
            if cfg[k].is_null() {
                return Ok(default);
            }
            let n = number(&cfg[k]).ok_or("invalid delegation limit")?;
            if n.fract() != 0.0 {
                return Err("invalid delegation limit");
            }
            Ok((n as usize).max(min))
        };
        Ok(Self {
            max_iterations: limit("max_iterations", default_iterations, 1)?,
            oneshot_max_children: limit("oneshot_max_children", 2, 0)?,
            prefix_stagger_seconds: number(&cfg["prefix_stagger_seconds"])
                .unwrap_or(0.0)
                .clamp(0.0, 60.0),
            max_concurrent_children: limit(
                "max_concurrent_children",
                DEFAULT_MAX_CONCURRENT_CHILDREN,
                1,
            )?,
            independent_completions: flag(&cfg["independent_completions"], false),
            worktree_isolation: flag(&cfg["worktree_isolation"], false),
            child_timeout_seconds: number(&cfg["child_timeout_seconds"])
                .filter(|n| *n > 0.0)
                .map(|n| n.max(30.0)),
            max_spawn_depth: limit("max_spawn_depth", MAX_DEPTH, 1)?,
            orchestrator_enabled: flag(&cfg["orchestrator_enabled"], true),
            inherit_mcp_toolsets: flag(&cfg["inherit_mcp_toolsets"], true),
        })
    }
    pub fn can_spawn(
        &self,
        parent_depth: usize,
        active: usize,
        count: usize,
        oneshot: bool,
    ) -> bool {
        count > 0
            && parent_depth < self.max_spawn_depth
            && (parent_depth == 0 || self.orchestrator_enabled)
            && (!oneshot || count <= self.oneshot_max_children)
            && count <= self.max_concurrent_children.saturating_sub(active)
    }
}
pub fn gateway_delegation_inline(
    cfg: &Value,
    messaging_surface: bool,
    interim_enabled: bool,
) -> bool {
    match cfg["delegation"]["gateway_mode"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "inline" => true,
        "background" | "async" => false,
        _ => messaging_surface && !interim_enabled,
    }
}
pub fn resolve_child_runtime(
    parent: &Value,
    selection: &Value,
    allowed: impl Fn(&str, &str, &str) -> bool,
) -> Result<Value, &'static str> {
    let pick = |k: &str| {
        selection[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let provider = pick("provider")
        .or_else(|| parent["provider"].as_str())
        .ok_or("missing provider")?;
    let model = pick("model")
        .or_else(|| parent["model"].as_str())
        .ok_or("missing model")?;
    let changed = parent["provider"] != provider;
    let url = pick("base_url")
        .or_else(|| {
            if changed {
                None
            } else {
                parent["base_url"].as_str()
            }
        })
        .unwrap_or("");
    if matches!(
        provider.to_ascii_lowercase().as_str(),
        "nous" | "nousresearch" | "nous-portal"
    ) || url.contains(['@', '?', '#'])
        || !allowed(provider, url, model)
    {
        return Err("child route not permitted");
    }
    let same = !changed
        && url.trim_end_matches('/')
            == parent["base_url"]
                .as_str()
                .unwrap_or("")
                .trim_end_matches('/');
    let mode = pick("api_mode").or_else(|| {
        if same {
            parent["api_mode"].as_str()
        } else {
            None
        }
    });
    if mode.is_some_and(|v| {
        !matches!(
            v,
            "chat_completions" | "codex_responses" | "anthropic_messages"
        )
    }) {
        return Err("unsupported child API mode");
    }
    let effort = pick("reasoning_effort").or_else(|| {
        if same {
            parent["reasoning_effort"].as_str()
        } else {
            None
        }
    });
    Ok(
        json!({"provider":provider,"model":model,"base_url":url,"api_mode":mode,"reasoning_effort":effort,"max_tokens":parent["max_tokens"].as_u64()}),
    )
}

crate::hermes_cli::config::readers! {
    UserConfig {
        delegation,
    }
    Cfg {
        api_mode,
        request_overrides,
        fallback_providers,
    }
    RoutingCfg {
        fallback_providers,
    }
}

crate::native::records::snapshot! {
    pub struct ResolvedReasoning {
        config: Option<serde_json::Map<String, serde_json::Value>>,
    }
}

pub fn matches_native_sdk_providers(value: &str) -> bool {
    matches!(value, "bedrock" | "vertex" | "google" | "google-genai")
}

crate::native::inputs::fields! {
    ClientKwargs {
        base_url,
    }
}

pub const MIN_SPAWN_DEPTH: usize = 1;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        api_mode || "",
    }
    Runtime {
        api_mode,
        args || [],
        base_url,
        command,
        model || null,
        provider,
    }
    Section {
        gateway_mode || "auto",
    }
    Values {
        api_mode,
    }
}

crate::native::inputs::required! {
    Backup {
        provider,
    }
    Kwargs {
        provider_data_collection,
    }
    Named {
        api_mode,
        base_url,
        provider,
    }
    Route {
        api_mode,
        provider,
    }
    Values {
        api_mode,
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        fallback_providers,
        request_overrides,
    }
    Full {
        delegation || {},
    }
    Merged {
        extra_body,
    }
    RoutingCfg {
        fallback_providers,
    }
    UserConfig {
        delegation,
    }
}

crate::native::inputs::edits! {
    Explicit {
        pop_extra_body remove ["extra_body"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_max_tokens ["max_tokens"],
        set_provider_data_collection ["provider_data_collection"],
    }
    Merged {
        set_extra_body ["extra_body"],
    }
    Named {
        set_api_mode ["api_mode"],
    }
    Values {
        set_api_mode ["api_mode"],
        set_fallback_providers ["fallback_providers"],
    }
}

crate::native::inputs::checks! {
    Values {
        has_api_mode ["api_mode"] truthy,
    }
}

crate::native::inputs::normalized! {
    Cfg {
        api_mode_strip_lower ["api_mode"] trim_lower true true => "",
    }
    Section {
        gateway_mode_strip_lower ["gateway_mode"] trim_lower true true => "auto",
    }
}
