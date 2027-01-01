//! Plugin-scoped methods. One registry belongs to one profile and activation.
use super::plugins_load_guard::LoadGuard;
use crate::{
    gateway::session_plugin_rpc::{
        ask_session_client, call_plugin_rpc, publish_session_event, resolve_plugin_rpc,
        ClientReply, PLUGIN_EVENT_PREFIX,
    },
    tools::mcp::transport::sensitive_arguments,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path, time::Duration};

pub type Handler = fn(&Value, Option<&str>) -> Result<Value, String>;
pub const MAX_CLIENT_REQUEST_TIMEOUT_S: f64 = 600.0;

pub fn plugin_event_name(plugin: &str, name: &str) -> Result<String, &'static str> {
    if !(1..=64).contains(&plugin.len())
        || !plugin
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
    {
        return Err("invalid plugin id");
    }
    if name.len() > 128
        || !name.split('.').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
    {
        return Err("invalid plugin event name");
    }
    Ok(format!("{PLUGIN_EVENT_PREFIX}{plugin}.{name}"))
}

#[derive(Debug, PartialEq, Eq)]
pub enum PluginClientRequestError {
    Unanswered,
    Failed(String),
    Invalid,
    Denied,
}

pub trait ClientHost {
    fn allowed(&self, home: &Path, session: &str, method: &str, payload: &Value) -> bool;
    fn sessions(&self, home: &Path) -> Vec<(String, Option<String>)>;
    fn targets(&self, home: &Path, session: &str) -> Vec<(u64, bool)>;
    fn interrupted(&self) -> bool;
    fn publish(&self, home: &Path, key: &str, event: &str, payload: &Value) -> bool;
    fn ask(
        &self,
        home: &Path,
        key: &str,
        target: u64,
        method: &str,
        payload: &Value,
        timeout: Duration,
    ) -> ClientReply;
}

pub struct PluginRpc<'a> {
    home: &'a Path,
    plugin: &'a str,
    guard: &'a LoadGuard,
    methods: BTreeMap<String, Handler>,
}

impl<'a> PluginRpc<'a> {
    pub fn new(
        home: &'a Path,
        plugin: &'a str,
        guard: &'a LoadGuard,
    ) -> Result<Self, &'static str> {
        plugin_event_name(plugin, "init")?;
        if !home.is_absolute() {
            return Err("absolute profile required");
        }
        Ok(Self {
            home,
            plugin,
            guard,
            methods: BTreeMap::new(),
        })
    }

    pub fn register_rpc(&mut self, name: &str, handler: Handler) -> Result<String, &'static str> {
        let method = plugin_event_name(self.plugin, name)?;
        self.guard
            .register("register_rpc", || {
                self.methods.insert(method.clone(), handler)
            })
            .ok_or("plugin unloaded")?;
        Ok(method)
    }

    pub fn plugin_rpc_handler(&self, method: &str) -> Option<Handler> {
        if self.guard.abandoned() {
            return None;
        }
        resolve_plugin_rpc(method, |key| self.methods.get(key).copied())
    }

    pub fn call(
        &self,
        host: &impl ClientHost,
        method: &str,
        params: &Value,
        serving: bool,
        capabilities: &[&str],
    ) -> Result<Value, &'static str> {
        let handler = self.plugin_rpc_handler(method).ok_or("method_not_found")?;
        let result = call_plugin_rpc(
            method,
            params,
            serving,
            capabilities,
            |method, sid| {
                !sensitive_arguments(params) && host.allowed(self.home, sid, method, params)
            },
            |_, args, session| {
                if self.guard.abandoned() {
                    return Err("plugin unloaded".into());
                }
                handler(args, session)
            },
        )?;
        if sensitive_arguments(&result) {
            return Err("sensitive plugin response");
        }
        Ok(result)
    }

    pub fn emit_to_session(
        &self,
        host: &impl ClientHost,
        session: &str,
        event: &str,
        payload: &Value,
    ) -> bool {
        let Ok(event) = plugin_event_name(self.plugin, event) else {
            return false;
        };
        if self.guard.abandoned()
            || session.is_empty()
            || sensitive_arguments(payload)
            || !host.allowed(self.home, session, &event, payload)
        {
            return false;
        }
        publish_session_event(
            session,
            &event,
            payload,
            &host.sessions(self.home),
            |key, name, body| !self.guard.abandoned() && host.publish(self.home, key, name, body),
        )
    }

    pub fn request_client(
        &self,
        host: &impl ClientHost,
        session: &str,
        name: &str,
        payload: &Value,
        timeout: Option<f64>,
    ) -> Result<Value, PluginClientRequestError> {
        use PluginClientRequestError::*;
        let timeout = timeout.unwrap_or(60.0);
        if session.is_empty() || !(timeout > 0.0 && timeout <= MAX_CLIENT_REQUEST_TIMEOUT_S) {
            return Err(Invalid);
        }
        let event = plugin_event_name(self.plugin, name).map_err(|_| Invalid)?;
        if self.guard.abandoned()
            || sensitive_arguments(payload)
            || !host.allowed(self.home, session, &event, payload)
        {
            return Err(Denied);
        }
        let reply = ask_session_client(
            session,
            &host.sessions(self.home),
            &json!({"plugin":self.plugin,"name":name,"payload":payload}),
            Duration::from_secs_f64(timeout),
            &host.targets(self.home, session),
            || self.guard.abandoned() || host.interrupted(),
            |key, id, method, body, left| host.ask(self.home, key, id, method, body, left),
        )
        .ok_or(Unanswered)?;
        if self.guard.abandoned() || sensitive_arguments(&reply) {
            return Err(Denied);
        }
        if reply["ok"] != true {
            return Err(Failed(
                reply["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("client request failed")
                    .into(),
            ));
        }
        Ok(reply["value"].clone())
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        ok,
        value,
    }
}

crate::native::inputs::checks! {
    Result {
        ok_is_not_true ["ok"] ne => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Deny;

    impl ClientHost for Deny {
        fn allowed(&self, _: &Path, _: &str, _: &str, _: &Value) -> bool {
            false
        }

        fn sessions(&self, _: &Path) -> Vec<(String, Option<String>)> {
            panic!("denied requests cannot enumerate sessions")
        }

        fn targets(&self, _: &Path, _: &str) -> Vec<(u64, bool)> {
            unreachable!()
        }

        fn interrupted(&self) -> bool {
            unreachable!()
        }

        fn publish(&self, _: &Path, _: &str, _: &str, _: &Value) -> bool {
            unreachable!()
        }

        fn ask(&self, _: &Path, _: &str, _: u64, _: &str, _: &Value, _: Duration) -> ClientReply {
            unreachable!()
        }
    }

    #[test]
    fn host_denial_precedes_dispatch_and_client_lookup() {
        let home = std::env::temp_dir();
        let gate = LoadGuard::default();
        let mut rpc = PluginRpc::new(&home, "example", &gate).unwrap();
        let name = rpc.register_rpc("run", |_, _| unreachable!()).unwrap();
        let args = json!({"session_id": "demo"});
        assert_eq!(
            rpc.call(&Deny, &name, &args, true, &["session:control"]),
            Err("permission_denied")
        );
        assert!(!rpc.emit_to_session(&Deny, "demo", "run", &args));
        assert_eq!(
            rpc.request_client(&Deny, "demo", "run", &args, None),
            Err(PluginClientRequestError::Denied)
        );
        for timeout in [0.0, -1.0, f64::NAN, f64::INFINITY, 601.0] {
            assert_eq!(
                rpc.request_client(&Deny, "demo", "run", &args, Some(timeout)),
                Err(PluginClientRequestError::Invalid)
            );
        }
        assert_eq!(
            rpc.request_client(&Deny, "demo", "run", &args, Some(600.0)),
            Err(PluginClientRequestError::Denied)
        );
    }

    #[test]
    fn cannot_register_outside_namespace_or_after_unload() {
        let home = std::env::temp_dir();
        let gate = LoadGuard::default();
        let mut rpc = PluginRpc::new(&home, "demo", &gate).unwrap();
        let name = rpc.register_rpc("x.y", |_, _| Ok(Value::Null)).unwrap();
        assert_eq!(name, "plugin.demo.x.y");
        assert!(rpc.plugin_rpc_handler("plugin.other.x.y").is_none());
        assert!(rpc.plugin_rpc_handler(&name).is_some());
        gate.abandon_load(|| {});
        assert!(rpc.plugin_rpc_handler(&name).is_none());
        assert!(rpc.register_rpc("late", |_, _| Ok(Value::Null)).is_err());
        for invalid in ["", "bad..name", "bad/name", ".name", "name."] {
            assert!(plugin_event_name("demo", invalid).is_err());
        }
    }
}
