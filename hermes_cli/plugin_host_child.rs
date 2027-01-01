//! Local activation state. Only pre-admitted Rust callbacks can be addressed.
use super::plugin_host_wire::{decode, encode, PROTOCOL_VERSION};
use super::plugin_rpc::plugin_event_name;
use super::plugin_sdk::services::HostPolicy;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub trait LocalCallbacks: HostPolicy {
    fn admitted(&self, plugin: &str, load: u64) -> bool;
    fn authorize_callback(&self, plugin: &str, load: u64, handle: u64, args: &Value) -> bool;
    fn invoke_local(
        &mut self,
        plugin: &str,
        load: u64,
        handle: u64,
        args: &Value,
    ) -> Result<Value, &'static str>;
    fn release(&mut self, plugin: &str, load: u64, handle: u64);
}

#[derive(Default)]
pub struct HostRuntime {
    loads: BTreeMap<String, u64>,
    latest: BTreeMap<String, u64>,
    owners: BTreeMap<u64, (String, u64)>,
    abandoned: BTreeSet<(String, u64)>,
    sequence: u64,
    stopped: bool,
}

impl HostRuntime {
    pub fn hello(&self) -> Result<Value, &'static str> {
        if self.stopped {
            return Err("host stopped");
        }
        Ok(json!({"protocol":PROTOCOL_VERSION,"pid":std::process::id(),"runtime":"rust"}))
    }

    pub fn load(
        &mut self,
        host: &impl LocalCallbacks,
        plugin: &str,
        load: u64,
    ) -> Result<(), &'static str> {
        plugin_event_name(plugin, "load")?;
        if self.stopped
            || !host.admitted(plugin, load)
            || !host.active(plugin, load)
            || self.loads.contains_key(plugin)
            || self.latest.get(plugin).copied().unwrap_or(0) >= load
            || self.abandoned.contains(&(plugin.into(), load))
        {
            return Err("activation refused");
        }
        self.latest.insert(plugin.into(), load);
        self.loads.insert(plugin.into(), load);
        Ok(())
    }

    pub fn live(&self, plugin: &str, load: u64) -> bool {
        !self.stopped
            && self.loads.get(plugin) == Some(&load)
            && !self.abandoned.contains(&(plugin.into(), load))
    }

    pub fn remember(&mut self, plugin: &str, load: u64) -> Result<u64, &'static str> {
        if !self.live(plugin, load) {
            return Err("abandoned activation");
        }
        self.sequence = self.sequence.checked_add(1).ok_or("reference limit")?;
        self.owners.insert(self.sequence, (plugin.into(), load));
        Ok(self.sequence)
    }

    pub fn invoke(
        &self,
        host: &mut impl LocalCallbacks,
        plugin: &str,
        load: u64,
        handle: u64,
        wire_args: &Value,
    ) -> Result<Value, &'static str> {
        if !self.live(plugin, load)
            || !host.active(plugin, load)
            || !self
                .owners
                .get(&handle)
                .is_some_and(|(p, g)| p == plugin && *g == load)
        {
            return Err("foreign or expired callback");
        }
        let args = decode(wire_args)?;
        if !host.admitted(plugin, load) || !host.authorize_callback(plugin, load, handle, &args) {
            return Err("callback denied");
        }
        let out = host.invoke_local(plugin, load, handle, &args)?;
        if !host.active(plugin, load) {
            return Err("plugin unloaded");
        }
        encode(&out)
    }

    pub fn release(
        &mut self,
        host: &mut impl LocalCallbacks,
        plugin: &str,
        load: u64,
        handle: u64,
    ) -> bool {
        if !self
            .owners
            .get(&handle)
            .is_some_and(|(p, g)| p == plugin && *g == load)
        {
            return false;
        }
        self.owners.remove(&handle);
        host.release(plugin, load, handle);
        true
    }

    pub fn abandon_load(&mut self, host: &mut impl LocalCallbacks, plugin: &str, load: u64) {
        self.abandoned.insert((plugin.into(), load));
        self.unload(host, plugin, load);
    }

    pub fn unload(&mut self, host: &mut impl LocalCallbacks, plugin: &str, load: u64) {
        if self.loads.get(plugin) != Some(&load) {
            return;
        }
        self.loads.remove(plugin);
        let ids: Vec<_> = self
            .owners
            .iter()
            .rev()
            .filter_map(|(&id, (p, g))| (p == plugin && *g == load).then_some(id))
            .collect();
        for id in ids {
            self.release(host, plugin, load, id);
        }
    }

    pub fn shutdown(&mut self, host: &mut impl LocalCallbacks) {
        self.stopped = true;
        for (name, load) in self.loads.clone() {
            self.unload(host, &name, load);
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_PLUGIN_HOST_LOG_LEVEL",
        InputType::Text,
        None,
    )]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ApiRevision {
        revision: String,
        app: serde_json::Value,
        modules: serde_json::Map<String, serde_json::Value>,
    }
}

crate::native::inputs::fields! {
    Params {
        args || [],
        body,
        entrypoint,
        forward,
        kwargs || {},
        load,
        manifest,
        name,
        promote,
        query || "",
        ref_field ["ref"],
        refs,
        report_delivery,
        revision || "",
        value,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        ctx_methods,
        load,
        manifest || {},
        plugin_id,
        profile_name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        endonym,
        rtl => false,
    }
    Value {
        async_field ["async"],
        method__ ["__method__"],
    }
}

crate::native::inputs::required! {
    Info {
        plugin_key,
    }
    Params {
        api_file,
        attr,
        base,
        capture,
        dashboard_dir,
        load,
        method,
        model_host,
        module_name,
        name,
        path,
        plugin,
        plugin_key,
        profile,
        ref_field ["ref"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        load ["load"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Params {
        plugin_key || "",
    }
    Ref {
        async_field ["async"],
        key || "",
        kind || "",
        name,
    }
}

crate::native::inputs::edits! {
    Payload {
        pop_kwargs remove ["kwargs"] => {},
    }
}

crate::native::inputs::checks! {
    Params {
        has_entrypoint ["entrypoint"] truthy,
        has_forward ["forward"] truthy,
        has_promote ["promote"] truthy,
        has_report_delivery ["report_delivery"] truthy,
    }
    Value {
        has_async ["async"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_and_abandoned_loads_cannot_create_references() {
        let mut runtime = HostRuntime::default();
        runtime.loads.insert("a".into(), 2);
        assert!(runtime.remember("a", 1).is_err());
        assert_eq!(runtime.remember("a", 2), Ok(1));
        runtime.abandoned.insert(("a".into(), 2));
        assert!(runtime.remember("a", 2).is_err());
        runtime.stopped = true;
        assert!(runtime.hello().is_err());
    }
}
