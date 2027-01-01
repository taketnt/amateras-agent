//! Loader and MCP observations for a single profile. No ownership comes from manifest tool claims.
use crate::{
    hermes_cli::plugins_manifest::portable_mcp_server_name,
    tools::{registry::Names, toolsets::Toolsets},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Loaded {
    pub version: Option<String>,
    pub disabled: bool,
    pub registered: Names,
}

/// Compare identities after the host has applied the connection environment.
#[derive(PartialEq, Eq)]
pub struct ServerIdentity {
    pub command: String,
    pub args: Vec<String>,
    pub url: String,
}

#[derive(Default)]
pub struct Server {
    pub owner: String,
    pub declared: Option<ServerIdentity>,
    pub native: Option<ServerIdentity>,
    pub registered: Names,
    pub cached: Names,
    pub connected: bool,
    pub recycled_stdio: bool,
    /// Host-rendered public state and sentence, never a raw transport error.
    pub status: Option<(String, String)>,
}
impl Server {
    fn belongs_to(&self, key: &str) -> bool {
        !key.is_empty()
            && self.owner == key
            && self.native.as_ref().is_none_or(|native| {
                (!native.command.is_empty() || !native.url.is_empty())
                    && Some(native) == self.declared.as_ref()
            })
    }
    fn state(&self) -> (&str, &str) {
        if self.connected || self.recycled_stdio {
            return ("connected", "");
        }
        if let Some((state, sentence)) = &self.status {
            if matches!(
                state.as_str(),
                "app_not_running"
                    | "hermes_not_connected"
                    | "endpoint_unavailable"
                    | "no_interactive_session"
                    | "version_too_old"
                    | "missing_app"
                    | "unsupported_gpu"
            ) {
                return (state, sentence);
            }
        }
        ("unknown", "")
    }
}
#[derive(Default)]
pub struct Registrations {
    pub loaded: BTreeMap<String, Loaded>,
    /// Indexed by resolved connection key, including cached lazy tools.
    pub servers: BTreeMap<String, Server>,
    pub connections: BTreeMap<String, String>,
}
impl Registrations {
    pub fn ownership(&self) -> BTreeMap<String, Names> {
        let reserved = Toolsets::builtin_tool_names();
        let mut owners: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        let mut add = |key, name| {
            if !reserved.contains(name) && !str::is_empty(name) {
                let owner = owners.entry(name).or_insert(Some(key));
                if *owner != Some(key) {
                    *owner = None
                }
            }
        };
        for (key, plugin) in &self.loaded {
            for name in &plugin.registered {
                add(key.as_str(), name.as_str())
            }
        }
        for server in self.servers.values().filter(|s| s.belongs_to(&s.owner)) {
            for name in server.registered.union(&server.cached) {
                add(&server.owner, name)
            }
        }
        let mut result = BTreeMap::<String, Names>::new();
        for (name, key) in owners {
            if let Some(k) = key {
                result.entry(k.into()).or_default().insert(name.into());
            }
        }
        result
    }
    pub fn rows(&self, key: &str, manifest: &Value) -> Vec<Value> {
        let Some(declared) =
            manifest["extensions"]["com.nousresearch.hermes"]["servers"].as_object()
        else {
            return vec![];
        };
        let names: Names = declared.keys().cloned().collect();
        names
            .into_iter()
            .map(|name| {
                let internal = portable_mcp_server_name(key, &name);
                let resolved = self.connections.get(&internal).unwrap_or(&internal);
                let (state, sentence) = self
                    .servers
                    .get(resolved)
                    .filter(|s| s.belongs_to(key))
                    .map(Server::state)
                    .unwrap_or(("unknown", ""));
                json!({"name":name,"state":state,"sentence":sentence})
            })
            .collect()
    }
}

impl Registrations {
    pub(super) fn restart_candidates(&self, key: &str, entry: &Value) -> Names {
        if entry["portable"] != true || entry["install_dir"].as_str().is_none_or(str::is_empty) {
            return Names::new();
        }
        entry["manifest"]["extensions"]["com.nousresearch.hermes"]["servers"]
            .as_object()
            .into_iter()
            .flat_map(|map| map.keys())
            .map(|name| portable_mcp_server_name(key, name))
            .filter(|name| {
                let resolved = self.connections.get(name).unwrap_or(name);
                self.servers
                    .get(resolved)
                    .is_some_and(|server| server.belongs_to(key))
            })
            .collect()
    }
}
