//! Explicitly attached local host. Restart decisions never launch processes.
use super::plugin_host_wire::{Channel, PROTOCOL_VERSION};
use super::plugin_rpc::plugin_event_name;
use super::plugin_sdk::services::{bind_services, HostPolicy, Service};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const START_TIMEOUT_SECS: u64 = 30;
pub const SHUTDOWN_GRACE_SECS: u64 = 3;
pub const ABANDON_ACK_SECS: u64 = 1;
pub const RESTART_BUDGET: usize = 3;
pub const RESTART_WINDOW_SECS: u64 = 600;

pub struct PluginHost {
    home: PathBuf,
    generation: u64,
    pid: Option<u32>,
    channel: Channel,
    loads: BTreeMap<String, u64>,
    deaths: VecDeque<Instant>,
    stopping: bool,
}

impl PluginHost {
    pub fn new(home: &Path) -> Result<Self, &'static str> {
        if !home.is_absolute() {
            return Err("absolute owner home required");
        }
        Ok(Self {
            home: home.into(),
            generation: 0,
            pid: None,
            channel: Channel::default(),
            loads: BTreeMap::new(),
            deaths: VecDeque::new(),
            stopping: false,
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn alive(&self) -> bool {
        self.pid.is_some() && !self.stopping
    }

    fn prune(&mut self, now: Instant) {
        self.deaths
            .retain(|&t| now.saturating_duration_since(t).as_secs() < RESTART_WINDOW_SECS);
    }

    pub fn attach(
        &mut self,
        home: &Path,
        hello: &Value,
        now: Instant,
        approved: bool,
    ) -> Result<u64, &'static str> {
        self.prune(now);
        if !approved
            || self.home.as_path() != home
            || self.alive()
            || self.stopping
            || self.deaths.len() > RESTART_BUDGET
            || hello["protocol"] != PROTOCOL_VERSION
        {
            return Err("host attachment refused");
        }
        let pid = hello["pid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|p| *p != 0)
            .ok_or("invalid host pid")?;
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("host generation exhausted")?;
        self.channel = Channel::default();
        self.pid = Some(pid);
        Ok(self.generation)
    }

    pub fn load(
        &mut self,
        host: &dyn HostPolicy,
        plugin: &str,
        load: u64,
    ) -> Result<(), &'static str> {
        if !self.alive() || self.loads.contains_key(plugin) || load == 0 {
            return Err("load refused");
        }
        plugin_event_name(plugin, "load")?;
        let services = bind_services(host, plugin, load)?;
        let home = services.profile_home()?;
        if home.as_str().map(Path::new) != Some(self.home())
            || !host.authorize(
                plugin,
                load,
                Service::Policy,
                &json!({"action":"host_load","home":self.home}),
            )
        {
            return Err("activation denied");
        }
        self.loads.insert(plugin.into(), load);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &mut self,
        host: &dyn HostPolicy,
        plugin: &str,
        generation: u64,
        load: u64,
        handle: u64,
        args: &Value,
        now: Instant,
        timeout: Duration,
    ) -> Result<(u64, Vec<u8>), &'static str> {
        if !self.alive()
            || generation != self.generation
            || self.loads.get(plugin) != Some(&load)
            || !host.active(plugin, load)
            || timeout.is_zero()
            || timeout.as_secs() > 600
        {
            return Err("inactive plugin or invalid deadline");
        }
        let body = json!({"plugin_key":plugin,"load":load,"ref":handle,"args":args});
        if !host.authorize(plugin, load, Service::Policy, &body) {
            return Err("callback denied");
        }
        self.channel.expire(now);
        self.channel
            .request(plugin, "invoke", &body, None, now, timeout)
    }

    pub fn result_of(
        &mut self,
        host: &dyn HostPolicy,
        generation: u64,
        plugin: &str,
        load: u64,
        reply: &Value,
        now: Instant,
    ) -> Result<Value, &'static str> {
        if !self.alive()
            || generation != self.generation
            || self.loads.get(plugin) != Some(&load)
            || !host.active(plugin, load)
        {
            return Err("expired activation");
        }
        self.channel.result_of(plugin, reply, now)
    }

    pub fn unload(&mut self, plugin: &str, load: u64) {
        if self.loads.get(plugin) == Some(&load) {
            self.channel.retire(plugin);
            self.loads.remove(plugin);
        }
    }

    /// Candidates for a future explicit restart. Exclude the plugin loading at failure.
    pub fn on_channel_close(
        &mut self,
        generation: u64,
        loading: Option<&str>,
        now: Instant,
    ) -> Vec<String> {
        if !self.alive() || generation != self.generation {
            return vec![];
        }
        self.prune(now);
        self.deaths.push_back(now);
        self.pid = None;
        self.channel.close();
        let old = std::mem::take(&mut self.loads);
        if self.deaths.len() > RESTART_BUDGET {
            return vec![];
        }
        old.into_keys()
            .filter(|k| Some(k.as_str()) != loading)
            .collect()
    }

    pub fn shutdown(&mut self) {
        self.stopping = true;
        self.channel.close();
        self.loads.clear();
        self.pid = None;
    }
}

crate::native::inputs::fields! {
    Kwargs {
        hook_name,
        source,
    }
    Params {
        args || [],
        event,
        facade || "",
        kwargs || {},
        load,
        method || "",
        payload,
        plugin_id,
        probe,
        session_id => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        async_field ["async"],
        sig,
    }
}

crate::native::inputs::required! {
    Fresh {
        generation,
    }
    Params {
        handle,
        ref_field ["ref"],
    }
    Ref {
        sdk_middleware,
    }
    Request {
        context,
    }
    Tagged {
        catalog_descriptor,
        object_ref,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Ref {
        sdk_middleware ["sdk_middleware"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ref {
        async_field ["async"],
        generation,
        live,
        methods || {},
        module,
        name || "callback",
        qualname,
        sig,
    }
}

crate::native::inputs::assign! {
    Params {
        set_profile_name ["profile_name"],
    }
    Ref {
        set_generation ["generation"],
    }
}

crate::native::inputs::checks! {
    Params {
        has_probe ["probe"] truthy,
        load_is_null ["load"] eq => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_budget_and_late_channel_close() {
        let root = std::env::temp_dir();
        let now = Instant::now();
        let hello = json!({"protocol":1,"pid":7});
        let mut h = PluginHost::new(&root).unwrap();
        for _ in 0..4 {
            let g = h.attach(&root, &hello, now, true).unwrap();
            h.on_channel_close(g - 1, None, now);
            assert!(h.alive());
            h.on_channel_close(g, None, now);
        }
        assert!(h.attach(&root, &hello, now, true).is_err());
        assert!(h
            .attach(&root, &hello, now + Duration::from_secs(600), true)
            .is_ok());
        h.shutdown();
        assert!(!h.alive());
    }
}
