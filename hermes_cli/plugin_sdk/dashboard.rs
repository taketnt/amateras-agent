//! Host-side bindings only. The manager supplies fresh activation data on each request.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activation {
    pub plugin_id: String,
    pub name: String,
    pub profile: String,
    pub generation: u64,
    pub instance: Option<u64>,
    pub manifest_revision: String,
}

pub trait DashboardHost {
    /// Resolve an admitted, active plugin in the current profile.
    fn resolve(&self, root: &Path, plugin: &str) -> Option<Activation>;
    fn reconcile_platforms(&self, activation: &Activation, wait: bool) -> Result<(), String>;
    fn methods(&self, activation: &Activation) -> Vec<String>;
}

pub fn request_method(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('_')
        && !name.starts_with("register_")
        && !matches!(name, "subscribe" | "on_unload" | "spawn_task")
}

#[derive(Default)]
pub struct HostedDashboards {
    served: BTreeSet<(String, String)>,
    bound: BTreeMap<PathBuf, (u64, Activation)>,
    next: u64,
}

impl HostedDashboards {
    pub fn serve(&mut self, plugin: &str, directory: &str) {
        self.served
            .insert((plugin.to_owned(), directory.to_owned()));
    }

    pub fn handle(&mut self, params: &Value, host: &impl DashboardHost) -> Result<Value, String> {
        let plugin = params["plugin"].as_str().ok_or("missing plugin")?;
        let dir = params["dashboard_dir"]
            .as_str()
            .ok_or("missing directory")?;
        if !self.served.contains(&(plugin.into(), dir.into())) {
            return Err("unregistered dashboard directory".into());
        }
        let root = Path::new(dir)
            .parent()
            .ok_or("invalid dashboard directory")?;
        let Some(active) = host.resolve(root, plugin) else {
            self.bound.remove(root);
            return Err("inactive plugin".into());
        };
        if params["op"] == "reconcile_platforms" {
            host.reconcile_platforms(&active, params["wait"] == true)?;
            return Ok(Value::Null);
        }
        if !self.bound.get(root).is_some_and(|(_, old)| old == &active) {
            self.next = self
                .next
                .checked_add(1)
                .ok_or("dashboard identifier exhausted")?;
            self.bound.insert(root.into(), (self.next, active.clone()));
        }
        let load = self.bound[root].0;
        let methods: BTreeSet<_> = host
            .methods(&active)
            .into_iter()
            .filter(|name| request_method(name))
            .collect();
        Ok(json!({
            "plugin_key": format!("dashboard:{load}:{}", active.name),
            "load": load, "plugin_id": active.plugin_id, "profile_name": active.profile,
            "manifest": {"name":active.name, "path":root}, "ctx_methods":methods
        }))
    }

    pub fn current(&self, root: &Path, load: u64, host: &impl DashboardHost) -> bool {
        self.bound.get(root).is_some_and(|(id, activation)| {
            *id == load && host.resolve(root, &activation.plugin_id).as_ref() == Some(activation)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host(u64);
    impl DashboardHost for Host {
        fn resolve(&self, _: &Path, plugin: &str) -> Option<Activation> {
            Some(Activation {
                plugin_id: plugin.into(),
                name: plugin.into(),
                profile: "p".into(),
                generation: self.0,
                instance: None,
                manifest_revision: "1".into(),
            })
        }

        fn reconcile_platforms(&self, _: &Activation, _: bool) -> Result<(), String> {
            unreachable!()
        }

        fn methods(&self, _: &Activation) -> Vec<String> {
            vec![
                "register_tool".into(),
                "get_config".into(),
                "spawn_task".into(),
            ]
        }
    }

    #[test]
    fn reloading_revokes_the_old_binding() {
        let mut server = HostedDashboards::default();
        let p = json!({"plugin":"x","dashboard_dir":"x/web"});
        assert!(server.handle(&p, &Host(1)).is_err());
        server.serve("x", "x/web");
        let first = server.handle(&p, &Host(1)).unwrap();
        assert_eq!(first["ctx_methods"], json!(["get_config"]));
        assert_eq!(server.handle(&p, &Host(1)).unwrap(), first);
        assert!(!server.current(Path::new("x"), 1, &Host(2)));
        assert_eq!(server.handle(&p, &Host(2)).unwrap()["load"], 2);
    }
}
