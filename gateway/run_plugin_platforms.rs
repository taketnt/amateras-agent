//! Restrict a plugin refresh to the served profile and the plugin's own adapters.
use super::{
    platform_registry::{bundled_metadata, SUPPORTED},
    run_adapters::AdapterLifecycle,
    run_platform_reconcile::{reconcile_plan, PlatformChangeLedger, PlatformPlan, Prints},
    run_sessions_only::RunnerMode,
    session_authorities::SessionAuthorities,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
/// Ownership comes from the trusted registry snapshot, never the reload request.
pub struct PluginPlatforms {
    pub plugin: String,
    pub owned: BTreeSet<String>,
}
impl PluginPlatforms {
    pub fn from_registry(
        plugin: &str,
        registry: &BTreeMap<String, String>,
    ) -> Result<Self, &'static str> {
        if plugin.trim().is_empty() || plugin.trim() != plugin {
            return Err("plugin key required");
        }
        let owned = registry
            .iter()
            .filter(|(name, owner)| {
                owner.as_str() == plugin
                    && name.as_str() != "api_server"
                    && SUPPORTED.contains(&name.as_str())
            })
            .map(|(name, _)| name.clone())
            .collect();
        Ok(Self {
            plugin: plugin.into(),
            owned,
        })
    }
    pub fn owns_env(&self, name: &str) -> bool {
        if name.is_empty() || name.starts_with("AMATERAS_") || name.starts_with("GATEWAY_") {
            return false;
        }
        let mut own = 0;
        let mut foreign = 0;
        let mut declared = false;
        for platform in SUPPORTED {
            let prefix = format!("{}_", platform.to_ascii_uppercase());
            let mine = self.owned.contains(platform);
            if name.starts_with(&prefix) {
                if mine {
                    own = own.max(prefix.len())
                } else {
                    foreign = foreign.max(prefix.len())
                }
            }
            if let Some(meta) = bundled_metadata(platform) {
                let matches = [
                    "allowed_users_env",
                    "allow_all_env",
                    "group_allowed_chats_env",
                    "allow_bots_env",
                    "cron_deliver_env_var",
                    "own_policy_env",
                    "required_env",
                ]
                .iter()
                .any(|k| {
                    meta[*k] == name
                        || meta[*k]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v == name))
                });
                if matches && !mine {
                    return false;
                }
                declared |= matches;
            }
        }
        (own > 0 || declared) && own >= foreign
    }
    fn filter(&self, all: &Prints) -> Prints {
        all.iter()
            .filter(|(name, _)| self.owned.contains(*name))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}
pub struct PlatformRefresh<'a> {
    pub profile: &'a str,
    pub mode: &'a RunnerMode,
    pub running: bool,
    pub file_backed: bool,
    pub adapters: &'a AdapterLifecycle,
    pub active: &'a BTreeSet<String>,
}
impl PlatformRefresh<'_> {
    /// Apply callbacks must complete locally or report a failure. Each successful
    /// operation is recorded independently, including partial refreshes.
    pub fn reconcile_plugin_platforms<T>(
        &self,
        scope: &PluginPlatforms,
        owners: &SessionAuthorities<T>,
        retiring: impl Fn(&T) -> bool,
        fresh: Result<&Prints, &'static str>,
        (built, ledger): (&mut Prints, &mut PlatformChangeLedger),
        mut apply: impl FnMut(&str, &str) -> Result<(), &'static str>,
    ) -> Result<PlatformPlan, &'static str> {
        self.mode.require_platforms()?;
        if !self.running || !self.file_backed {
            return Err("gateway unavailable or explicit configuration");
        }
        if !owners
            .local_bots(retiring)
            .iter()
            .any(|p| p.name == self.profile && p.problem.is_none() && !p.retiring)
        {
            return Err("profile unavailable");
        }
        let wanted = scope.filter(fresh?);
        let (plan, deferred) = reconcile_plan(
            self.profile,
            Ok(&wanted),
            &scope.filter(built),
            self.adapters,
            self.active,
        )?;
        let mut receipt = json!({"profile":self.profile,"applied":true,"pending":!deferred.is_empty(),"deferred":deferred,"started":[],"restarted":[],"stopped":[],"installed":[],"reasons":{}});
        for name in &plan.forget {
            built.remove(name);
        }
        for (verb, names) in [
            ("stopped", &plan.stop),
            ("restarted", &plan.restart),
            ("started", &plan.start),
        ] {
            for name in names {
                if let Err(reason) = apply(verb, name) {
                    receipt["reasons"][name.as_str()] = json!(reason);
                    receipt["applied"] = json!(false);
                    ledger.record(receipt)?;
                    return Err(reason);
                }
                if verb == "stopped" {
                    built.remove(name);
                } else {
                    built.insert(name.clone(), wanted[name].clone().built());
                }
                if let Some(v) = receipt[verb].as_array_mut() {
                    v.push(json!(name));
                }
            }
        }
        ledger.record(receipt)?;
        Ok(plan)
    }
}

crate::native::inputs::fields! {
    Params {
        plugin,
    }
}
