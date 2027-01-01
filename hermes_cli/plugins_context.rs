//! Registration surface for one host-admitted plugin activation.
use super::{
    plugin_events::{event_payload, inventory, plugin_event_name},
    plugin_sdk::services::{bind_services, HostPolicy, Service, Services},
    plugins_dispatch::{Binding, Dispatch, Kind, Owner},
    plugins_load_guard::LoadGuard,
};
use crate::{
    approval::context::ApprovalContext,
    tools::mcp::{
        call_failures::CallFailure, handlers::call_tool, policy::McpPolicy,
        transport::sensitive_arguments,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct PluginContext<'a> {
    owner: Owner,
    host: &'a dyn HostPolicy,
    services: Services<'a>,
    guard: LoadGuard,
    allowed_mcp: BTreeSet<String>,
}

fn config_key(key: &str) -> bool {
    key.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            && !matches!(
                part.to_ascii_lowercase().as_str(),
                "secret" | "secrets" | "env" | "password" | "credentials" | "api_key" | "token"
            )
    })
}

impl<'a> PluginContext<'a> {
    /// Only the operator's admitted set and server allowlist may be passed here.
    pub fn bind(
        host: &'a dyn HostPolicy,
        plugin: &'a str,
        generation: u64,
        admitted: &BTreeSet<String>,
        allowed_mcp: BTreeSet<String>,
    ) -> Result<Self, &'static str> {
        if !admitted.contains(plugin) || matches!(plugin, "amateras" | "hermes") {
            return Err("plugin not admitted");
        }
        plugin_event_name(plugin, "register")?;
        let services = bind_services(host, plugin, generation)?;
        Ok(Self {
            owner: Owner {
                plugin: plugin.into(),
                generation,
            },
            host,
            services,
            guard: LoadGuard::default(),
            allowed_mcp,
        })
    }

    pub fn plugin_id(&self) -> &str {
        &self.owner.plugin
    }

    fn active(&self) -> Result<(), &'static str> {
        if self.guard.abandoned() {
            return Err("plugin unloaded");
        }
        self.services.ensure_active()
    }

    fn check(&self, service: Service, args: &Value) -> Result<(), &'static str> {
        self.active()?;
        if sensitive_arguments(args)
            || !self
                .host
                .authorize(self.plugin_id(), self.owner.generation, service, args)
        {
            return Err("plugin operation denied");
        }
        self.active()
    }

    pub fn inventory(&self) -> Result<Value, &'static str> {
        self.active()?;
        inventory(self.services)
    }

    pub fn has_plugin(&self, id: &str) -> Result<bool, &'static str> {
        Ok(self.inventory()?["plugins"]
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p["key"] == id && p["enabled"] == true)))
    }

    pub fn has_provider(&self, family: &str, name: &str) -> Result<bool, &'static str> {
        self.active()?;
        self.services.has_provider(family, name)
    }

    pub fn get_config(&self, key: &str, default: &Value) -> Result<Value, &'static str> {
        self.active()?;
        if !config_key(key) {
            return Err("invalid plugin-relative key");
        }
        let v = self
            .services
            .invoke(Service::Settings, &json!({"action":"get","key":key}))?;
        Ok(if v.is_null() { default.clone() } else { v })
    }

    pub fn set_config(&self, key: &str, value: &Value) -> Result<(), &'static str> {
        self.active()?;
        if !config_key(key) {
            return Err("invalid plugin-relative key");
        }
        self.services
            .invoke(
                Service::Settings,
                &json!({"action":"set","key":key,"value":value}),
            )
            .map(|_| ())
    }

    pub fn register(
        &self,
        bus: &mut Dispatch,
        kind: Kind,
        name: &str,
        callback: u64,
    ) -> Result<u64, &'static str> {
        let method = match kind {
            Kind::Event => {
                let (owner, event) = name.split_once(':').ok_or("missing event namespace")?;
                plugin_event_name(owner, event)?;
                "subscribe"
            }
            Kind::Middleware => "register_middleware",
            Kind::Held => "register_held_transform",
            Kind::Hook => "register_hook",
            Kind::Observer => "register_observer",
        };
        self.check(
            Service::Events,
            &json!({"action":method,"name":name,"callback":callback}),
        )?;
        self.guard
            .register(method, || {
                bus.register(Binding {
                    owner: self.owner.clone(),
                    kind,
                    name: name.into(),
                    callback,
                })
            })
            .ok_or("plugin unloaded")?
    }

    pub fn emit(
        &self,
        bus: &mut Dispatch,
        event: &str,
        payload: Option<&Value>,
        depth: u8,
    ) -> Result<usize, &'static str> {
        plugin_event_name(self.plugin_id(), event)?;
        let name = format!("{}:{event}", self.plugin_id());
        let payload = event_payload(payload)?;
        self.check(
            Service::Events,
            &json!({"action":"emit","name":name,"payload":payload}),
        )?;
        Ok(bus.enqueue(&name, payload, depth))
    }

    pub fn register_system_prompt_section(
        &self,
        bus: &mut Dispatch,
        id: &str,
        text: &str,
        position: &str,
        cap: Option<usize>,
    ) -> Result<(), &'static str> {
        if position != "after_memory" {
            return Err("unsupported section position");
        }
        self.check(
            Service::Events,
            &json!({"action":"register_system_prompt_section","id":id,"text":text,"cap":cap}),
        )?;
        self.guard
            .register("register_system_prompt_section", || {
                bus.section(self.owner.clone(), id, text, cap)
            })
            .ok_or("plugin unloaded")?
    }

    pub fn unload(&self, bus: &mut Dispatch) {
        self.guard.abandon_load(|| bus.unload(&self.owner));
    }

    pub fn call_mcp(
        &self,
        policy: &mut McpPolicy,
        approval: &ApprovalContext,
        tool: &str,
        args: &Value,
        timeout: u64,
        mut dispatch: impl FnMut(&str, &Value, u64) -> Result<Value, CallFailure>,
    ) -> Result<Value, String> {
        let server = policy.server();
        if !args.is_object() || !self.allowed_mcp.contains(server) {
            return Err("MCP server denied".into());
        }
        let timeout = timeout.clamp(1, 600);
        self.check(
            Service::Mcp,
            &json!({"server":server,"tool":tool,"args":args,"timeout":timeout}),
        )?;
        let reply = call_tool(policy, approval, tool, args, false, |method, p| {
            dispatch(method, p, timeout)
        })?;
        self.active()?;
        if sensitive_arguments(&reply) {
            return Err("sensitive reply".into());
        }
        Ok(mcp_envelope(&reply.to_string(), 100_000))
    }
}

pub fn mcp_envelope(raw: &str, limit: usize) -> Value {
    let parsed = serde_json::from_str::<Value>(raw).unwrap_or(Value::Null);
    let (key, mut out) = if let Some(error) = parsed.get("error") {
        ("error", json!({"ok":false,"error":error}))
    } else if let Some(result) = parsed.get("result") {
        let mut reply = json!({"ok":true,"result":result});
        if let Some(content) = parsed.get("structuredContent") {
            reply["structuredContent"] = content.clone();
        }
        ("result", reply)
    } else {
        let value = if parsed.is_null() { json!(raw) } else { parsed };
        ("result", json!({"ok":true,"result":value}))
    };
    if let Some(s) = out[key].as_str() {
        if s.chars().count() > limit && serde_json::from_str::<Value>(s).is_err() {
            let mut clipped = s.chars().take(limit.saturating_sub(1)).collect::<String>();
            if limit > 0 {
                clipped.push('…');
            }
            out[key] = json!(clipped);
            out["truncated"] = json!(true);
        }
    }
    out
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_GATEWAY_SESSION", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
        Input::new("_AMATERAS_GATEWAY", InputType::Text, None),
    ]
};

pub fn matches_plugin_category_roots(value: &str) -> bool {
    matches!(
        value,
        "image_gen"
            | "video_gen"
            | "web"
            | "browser"
            | "tts"
            | "transcription"
            | "memory"
            | "context_engine"
            | "cron_providers"
            | "computer_use"
            | "platforms"
            | "delegation"
            | "secret_sources"
            | "terminal_env"
            | "model-providers"
            | "config_backends"
    )
}

crate::native::inputs::fields! {
    EntryKwargs {
        trusted_inbound,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        config,
        settings,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        endonym,
        rtl => false,
    }
    Spec {
        required,
    }
}

crate::native::inputs::required! {
    Action {
        path,
    }
    Parsed {
        error,
        result,
        structured_content ["structuredContent"],
    }
    Root {
        description,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        parent_agent ["parent_agent"],
    }
    Parsed {
        error ["error"],
        result ["result"],
        structured_content ["structuredContent"],
    }
}

crate::native::inputs::assign! {
    Envelope {
        set_structured_content ["structuredContent"],
    }
    Fields {
        set_required_env ["required_env"],
    }
    Kwargs {
        set_parent_agent ["parent_agent"],
    }
}

crate::native::inputs::checks! {
    EntryKwargs {
        has_trusted_inbound ["trusted_inbound"] truthy,
    }
    Spec {
        has_required ["required"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_scope_and_structured_results() {
        assert!(!config_key("../x"));
        assert!(!config_key("service.token"));
        assert!(config_key("cache.limit"));
        let raw = json!({"result":"long text","structuredContent":{"n":123}}).to_string();
        let clipped = mcp_envelope(&raw, 3);
        assert_eq!(clipped["result"], "lo…");
        assert_eq!(clipped["structuredContent"]["n"], 123);
        assert_eq!(mcp_envelope("[1,2,3]", 1)["result"], json!([1, 2, 3]));
    }
}
