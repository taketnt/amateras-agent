use super::{
    plugin_validate::ValidationReport,
    plugins_activation::{plugin_activation_summary, Registrations},
    plugins_admission::Selection,
    plugins_discovery::{gate_manifest, resolve_manifest_winners, Gate, Manifest, Winners},
    plugins_install_scan::ScanResult,
    plugins_loader::{load_timeout, run_with_load_deadline, verify_snapshot},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub struct VerifiedInput {
    pub report: ValidationReport,
    pub scan: ScanResult,
    pub fingerprint: [u8; 32],
}

/// Only the trusted local adapter may supply evidence and prepare registrations.
/// Publication must recheck the snapshot and swap all registrations atomically.
pub trait LocalHost {
    fn inspect(&self, manifest: &Manifest) -> Result<VerifiedInput, String>;
    fn prepare(
        &self,
        manifest: &Manifest,
        fingerprint: [u8; 32],
    ) -> Result<Box<dyn FnOnce() -> Result<Registrations, String> + Send>, String>;
    fn publish(&mut self, next: &BTreeMap<String, ([u8; 32], Registrations)>)
        -> Result<(), String>;
}

#[derive(Default)]
pub struct PluginManager {
    pub installed: Winners,
    pub deferred: BTreeSet<String>,
    pub providers: BTreeSet<String>,
    pub failed: BTreeMap<String, String>,
    pub skipped: BTreeMap<String, String>,
    active: BTreeMap<String, ([u8; 32], Registrations)>,
}

impl PluginManager {
    pub fn activation_summaries(&self) -> Vec<Value> {
        self.active
            .iter()
            .filter_map(|(key, (_, r))| {
                self.installed
                    .get(key)
                    .map(|m| plugin_activation_summary(m, r))
            })
            .collect()
    }

    pub fn discover_and_load(
        &mut self,
        rows: Vec<Manifest>,
        selection: &Selection,
        removed: &[Value],
        config: &Value,
        host: &mut impl LocalHost,
    ) -> Result<(), String> {
        let mut next = Self {
            installed: resolve_manifest_winners(rows),
            ..Self::default()
        };
        let mut pending = BTreeSet::new();
        for (key, m) in &next.installed {
            match gate_manifest(
                m,
                &next.installed,
                &selection.enabled,
                &selection.disabled,
                removed,
            ) {
                Gate::Skip(reason) => {
                    next.skipped.insert(key.clone(), reason.into());
                }
                Gate::Provider => {
                    next.providers.insert(key.clone());
                }
                Gate::Defer => {
                    next.deferred.insert(key.clone());
                }
                Gate::Load | Gate::LoadNow => {
                    pending.insert((m.kind != "backend", key.clone()));
                }
            }
        }
        let deadline = load_timeout(config);
        while !pending.is_empty() {
            let previous = pending.len();
            let mut waiting = BTreeSet::new();
            for (priority, key) in pending {
                let m = &next.installed[&key];
                if !m
                    .requires_plugins
                    .iter()
                    .all(|dep| next.active.contains_key(dep))
                {
                    waiting.insert((priority, key));
                    continue;
                }
                let attempt = host.inspect(m).and_then(|e| {
                    verify_snapshot(&e.report, &e.scan, e.fingerprint)?;
                    let prepare = host.prepare(m, e.fingerprint)?;
                    let registrations = run_with_load_deadline(deadline, prepare)?;
                    if !registrations.missing_dependencies.is_empty() {
                        return Err("unavailable plugin dependencies".into());
                    }
                    Ok((e.fingerprint, registrations))
                });
                match attempt {
                    Ok(batch) => {
                        next.active.insert(key, batch);
                    }
                    Err(reason) => {
                        next.failed.insert(key, reason);
                    }
                }
            }
            if waiting.len() == previous {
                for (_, key) in waiting {
                    next.failed
                        .insert(key, "missing, failed or cyclic dependency".into());
                }
                break;
            }
            pending = waiting;
        }
        host.publish(&next.active)?;
        *self = next;
        Ok(())
    }
}

#[test]
fn cycles_do_not_enter_host_or_publish_failed_replacement() {
    use super::plugins_discovery::sample;
    struct Host(bool);
    impl LocalHost for Host {
        fn inspect(&self, _: &Manifest) -> Result<VerifiedInput, String> {
            panic!()
        }
        fn prepare(
            &self,
            _: &Manifest,
            _: [u8; 32],
        ) -> Result<Box<dyn FnOnce() -> Result<Registrations, String> + Send>, String> {
            panic!()
        }
        fn publish(
            &mut self,
            next: &BTreeMap<String, ([u8; 32], Registrations)>,
        ) -> Result<(), String> {
            assert!(next.is_empty());
            if self.0 {
                Ok(())
            } else {
                Err("changed".into())
            }
        }
    }
    let mut m = sample("exa");
    m.requires_plugins.push("exa".into());
    let mut manager = PluginManager::default();
    let selection = Selection {
        enabled: BTreeSet::from(["exa".into()]),
        ..Selection::default()
    };
    manager
        .discover_and_load(vec![m], &selection, &[], &Value::Null, &mut Host(true))
        .unwrap();
    assert!(manager.failed.contains_key("exa"));
    assert!(manager
        .discover_and_load(vec![], &selection, &[], &Value::Null, &mut Host(false))
        .is_err());
    assert!(manager.failed.contains_key("exa"));
}

crate::hermes_cli::config::readers! {
    PluginsCfg {
        hook_callback_timeout,
    }
    RawConfig {
        plugins,
    }
    PluginsConfig {
        enabled,
        disabled => [],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct PreToolCallDirective {
        action: Option<String> => null,
        message: Option<String> => null,
        rule_key: Option<String> => null,
        modified_args: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::failure::named! {
    PluginToolOverrideError: ["PermissionError", "OSError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        busy_policy,
        description => "",
        frontmatter => {},
    }
    Result {
        action,
        approved,
        args,
        decision || "",
        error_context,
        message,
        reason,
    }
}

pub const DELIVERY_SWEEP_WAIT_SECONDS: f64 = 5.0;

crate::native::inputs::required! {
    Blob {
        toolset_default_platforms,
    }
    Entry {
        handler,
        path,
    }
    PluginsCfg {
        hook_callback_timeout,
    }
    Result {
        error_context,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Blob {
        toolset_default_platforms ["toolset_default_platforms"],
    }
    Result {
        action ["action"],
        decision ["decision"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        action_or_decision ["action", "decision"],
        message_or_reason ["message", "reason"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Blob {
        toolset_keys,
    }
    PluginsCfg {
        hook_callback_timeout,
    }
    PluginsConfig {
        disabled => [],
        enabled,
    }
    RawConfig {
        plugins,
    }
    Result {
        rule_key,
    }
}

crate::native::inputs::assign! {
    Winner {
        set_error_context ["error_context"],
        set_message ["message"],
    }
}

crate::native::inputs::checks! {
    Entry {
        busy_policy_is_dispatch ["busy_policy"] eq => "dispatch",
    }
    PluginsCfg {
        hook_callback_timeout_is_null ["hook_callback_timeout"] eq => null,
    }
    Result {
        has_approved ["approved"] truthy,
    }
}

crate::native::inputs::normalized! {
    Result {
        decision_strip_lower ["decision"] trim_lower false true => "",
    }
}
