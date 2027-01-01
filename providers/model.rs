//! Explicitly registered model transports. Neither transport starts a client.
use super::{
    __init__::Registry,
    base::{contains_secrets, ProviderProfile},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct ApiEndpoint {
    pub base_url: String,
    pub env_vars: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct AcpOptions {
    pub env: BTreeMap<String, String>,
    pub select_model: bool,
    pub timeout: Option<f64>,
}
impl Default for AcpOptions {
    fn default() -> Self {
        Self {
            env: BTreeMap::new(),
            select_model: true,
            timeout: None,
        }
    }
}
#[derive(Clone, Default)]
pub struct ExternalProcess {
    pub command: String,
    pub args: Vec<String>,
    pub command_env_vars: Vec<String>,
    pub args_env_var: String,
    pub acp: Option<AcpOptions>,
    pub custom_client: bool,
}
impl ExternalProcess {
    pub fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty()
            || self.command.chars().any(char::is_control)
            || self.args.iter().any(|s| s.contains('\0'))
        {
            return Err("invalid external process specification".into());
        }
        if let Some(opts) = &self.acp {
            if self.custom_client {
                return Err("ACP options require the built-in client".into());
            }
            if opts.timeout.is_some_and(|n| !n.is_finite() || n <= 0.) {
                return Err("invalid ACP timeout".into());
            }
            acp_environment(opts, &BTreeMap::new())?;
        }
        Ok(())
    }
}
/// A small allowlist of non-credential preferences, never inherited from
/// std::env. The host supplies any executable selection separately.
pub fn acp_environment(
    opts: &AcpOptions,
    base: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut env = BTreeMap::new();
    for (key, v) in base.iter().chain(opts.env.iter()) {
        if !matches!(
            key.as_str(),
            "LANG" | "LC_ALL" | "LC_CTYPE" | "TZ" | "TERM" | "NO_COLOR" | "COLORTERM"
        ) || v.chars().any(char::is_control)
            || env.insert(key.clone(), v.clone()).is_some()
        {
            return Err("invalid or duplicated ACP environment key".into());
        }
    }
    Ok(env)
}
#[derive(Clone)]
pub enum Transport {
    Api(ApiEndpoint),
    Process(ExternalProcess),
}
pub struct ModelProvider {
    pub name: String,
    pub transport: Transport,
    pub aliases: Vec<String>,
    pub display_name: String,
    pub models: Vec<String>,
    pub supports_streaming: Option<bool>,
    pub request_timeout_seconds: Option<f64>,
    pub stale_timeout_seconds: Option<f64>,
}
impl ModelProvider {
    pub fn new(name: &str, transport: Transport) -> Self {
        Self {
            name: name.into(),
            transport,
            aliases: vec![],
            display_name: String::new(),
            models: vec![],
            supports_streaming: None,
            request_timeout_seconds: None,
            stale_timeout_seconds: None,
        }
    }
    pub fn profile(&self) -> Result<ProviderProfile, String> {
        if [self.request_timeout_seconds, self.stale_timeout_seconds]
            .into_iter()
            .flatten()
            .any(|n| !n.is_finite() || n <= 0.)
        {
            return Err("invalid timeout".into());
        }
        let mut value = json!({"name":self.name,"aliases":self.aliases,"display_name":self.display_name,
            "fallback_models":self.models,"supports_streaming":self.supports_streaming,
            "request_timeout_seconds":self.request_timeout_seconds,"stale_timeout_seconds":self.stale_timeout_seconds});
        match &self.transport {
            Transport::Api(spec) => {
                value["base_url"] = json!(spec.base_url);
                value["env_vars"] = json!(spec.env_vars);
            }
            Transport::Process(spec) => {
                spec.validate()?;
                value["base_url"] = json!(format!("acp://{}", self.name));
                value["auth_type"] = json!("external_process");
                value["use_builtin_acp"] = json!(!spec.custom_client);
                value["process_command"] = json!(spec.command);
                value["process_args"] = json!(spec.args);
                value["process_command_env_vars"] = json!(spec.command_env_vars);
                value["process_args_env_var"] = json!(spec.args_env_var);
                value["supports_model_listing"] = json!(false);
                value["supports_health_check"] = json!(false);
                if let Some(options) = &spec.acp {
                    value["acp_options"] = json!({"select_model":options.select_model,"timeout":options.timeout,"env":options.env})
                }
            }
        }
        ProviderProfile::from_mapping(&value)
    }
    pub fn register(&self, registry: &mut Registry) -> Result<(), String> {
        registry.register_provider(self.profile()?)
    }
    pub fn build_api_kwargs_extras(
        &self,
        reasoning: &Value,
        context: &Value,
        options: impl FnOnce(&RequestContext) -> Value,
    ) -> Result<(Value, Value), String> {
        let request = options(&request_context(reasoning, context));
        if !request.is_object() || contains_secrets(&request) {
            return Err("invalid request options".into());
        }
        Ok(if matches!(&self.transport, Transport::Process(_)) {
            (json!({}), request)
        } else {
            (request, json!({}))
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestContext {
    pub model: String,
    pub effort: Option<String>,
    pub auxiliary: bool,
    pub delegated_child: bool,
}
pub fn request_context(reasoning: &Value, context: &Value) -> RequestContext {
    let effort = if reasoning["enabled"] == false {
        Some("none".to_owned())
    } else {
        reasoning["effort"].as_str().map(str::to_owned)
    };
    RequestContext {
        model: context["model"].as_str().unwrap_or_default().into(),
        effort,
        auxiliary: context.get("session_id").is_none(),
        delegated_child: context["cache_scope_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("sub_")),
    }
}
/// Project metering counts only. No pricing or account lookup.
pub fn call_usage(usage: &Value) -> Value {
    let mut result = json!({});
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
    ] {
        result[key] = json!(usage[key].as_u64().unwrap_or(0))
    }
    result
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        effort,
        enabled,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ApiEndpoint {
        base_url,
        env_vars,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        cache_scope_id,
        model || "",
    }
}

crate::native::inputs::required! {
    Cost {
        amount_usd,
        label,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Context {
        session_id ["session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cost {
        breakdown || {},
    }
    ReasoningConfig {
        effort,
        enabled,
    }
}

crate::native::inputs::assign! {
    ClientKwargs {
        set_env ["env"],
    }
    Namespace {
        set_build_api_kwargs_extras ["build_api_kwargs_extras"],
        set_fetch_account_usage ["fetch_account_usage"],
        set_get_usage_cost ["get_usage_cost"],
    }
}
