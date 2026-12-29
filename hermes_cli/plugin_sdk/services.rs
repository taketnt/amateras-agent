//! Activation-scoped service access. The host provides public projections and decides every operation.
pub use super::model_host::{
    model_manifest, process_env, ModelHost, ModelSecrets, ProfileModelHost,
};
use serde_json::{json, Value};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Settings,
    Redaction,
    Policy,
    Sessions,
    Backends,
    Http,
    Models,
    Media,
    Tools,
    Cron,
    Mcp,
    HostSettings,
    State,
    Events,
    DataDir,
    LegacyDataDir,
    CuratedMemory,
    ProfileHome,
    MediaDir,
    HasProvider,
    Inventory,
    Profiles,
    CliPrefix,
    ProcessRole,
    Skills,
}
pub trait HostPolicy {
    fn active(&self, plugin: &str, generation: u64) -> bool;
    fn authorize(&self, plugin: &str, generation: u64, service: Service, args: &Value) -> bool;
    fn invoke(
        &self,
        plugin: &str,
        generation: u64,
        service: Service,
        args: &Value,
    ) -> Result<Value, &'static str>;
}
#[derive(Clone, Copy)]
pub struct Services<'a> {
    host: &'a dyn HostPolicy,
    plugin: &'a str,
    generation: u64,
}
pub fn bind_services<'a>(
    host: &'a dyn HostPolicy,
    plugin: &'a str,
    generation: u64,
) -> Result<Services<'a>, &'static str> {
    if plugin.trim().is_empty() || !host.active(plugin, generation) {
        return Err("plugin unavailable");
    }
    Ok(Services {
        host,
        plugin,
        generation,
    })
}
impl Services<'_> {
    pub fn ensure_active(&self) -> Result<(), &'static str> {
        if self.host.active(self.plugin, self.generation) {
            Ok(())
        } else {
            Err("plugin unloaded")
        }
    }
    pub fn invoke(&self, service: Service, args: &Value) -> Result<Value, &'static str> {
        self.ensure_active()?;
        if crate::tools::mcp::transport::sensitive_arguments(args)
            || !self
                .host
                .authorize(self.plugin, self.generation, service, args)
        {
            return Err("service refused");
        }
        self.ensure_active()?;
        let v = self
            .host
            .invoke(self.plugin, self.generation, service, args)?;
        self.ensure_active()?;
        if crate::tools::mcp::transport::sensitive_arguments(&v) {
            return Err("sensitive service result");
        }
        Ok(v)
    }
    pub fn data_dir(&self) -> Result<Value, &'static str> {
        self.invoke(Service::DataDir, &Value::Null)
    }
    pub fn legacy_data_dir(&self) -> Result<Value, &'static str> {
        self.invoke(Service::LegacyDataDir, &Value::Null)
    }
    pub fn profile_home(&self) -> Result<Value, &'static str> {
        self.invoke(Service::ProfileHome, &Value::Null)
    }
    pub fn media_dir(&self, kind: &str) -> Result<Value, &'static str> {
        self.invoke(Service::MediaDir, &json!({"kind":kind}))
    }
    pub fn has_provider(&self, family: &str, name: &str) -> Result<bool, &'static str> {
        self.invoke(Service::HasProvider, &json!({"family":family,"name":name}))?
            .as_bool()
            .ok_or("invalid provider result")
    }
    pub fn inventory(&self) -> Result<Value, &'static str> {
        self.invoke(Service::Inventory, &Value::Null)
    }
    pub fn profiles(&self) -> Result<Value, &'static str> {
        self.invoke(Service::Profiles, &Value::Null)
    }
    pub fn cli_prefix(&self) -> Result<Value, &'static str> {
        self.invoke(Service::CliPrefix, &Value::Null)
    }
    pub fn process_role(&self) -> Result<Value, &'static str> {
        self.invoke(Service::ProcessRole, &Value::Null)
    }
    pub fn skills(&self) -> Result<Value, &'static str> {
        self.invoke(Service::Skills, &Value::Null)
    }
    pub fn curated_memory(&self, target: &Value) -> Result<Value, &'static str> {
        self.invoke(Service::CuratedMemory, target)
    }
}
