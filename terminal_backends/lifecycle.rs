//! Registry owned by one execution host. Exclusive borrows pin environments during use.
use super::{
    backends::{BackendRegistry, Environment, Options, Prepared},
    plugin::SandboxIdentity,
    streams::{Scope, TerminalResult},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(300);
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    task: String,
    principal: Option<SandboxIdentity>,
    scope: Scope,
}
struct Slot {
    environment: Environment,
    activity: Instant,
    closing: bool,
    home: Option<std::path::PathBuf>,
}
#[derive(Default)]
pub struct Lifecycle {
    slots: BTreeMap<Key, Slot>,
}
impl Lifecycle {
    pub fn ensure_task_env(
        &mut self,
        registry: &BackendRegistry,
        task: &str,
        options: Options,
    ) -> TerminalResult<&mut Environment> {
        self.ensure(registry, task, options, None)
    }
    pub fn ensure_prepared(
        &mut self,
        registry: &BackendRegistry,
        plan: Prepared,
    ) -> TerminalResult<&mut Environment> {
        let task = plan.settings.task_id.clone();
        self.ensure(registry, &task, plan.options.clone(), Some(plan))
    }
    fn ensure(
        &mut self,
        registry: &BackendRegistry,
        task: &str,
        options: Options,
        plan: Option<Prepared>,
    ) -> TerminalResult<&mut Environment> {
        if !crate::agent::terminal_env_provider::clean_label(task) || task.trim() != task {
            return Err("missing terminal task");
        }
        let key = Key {
            task: task.to_owned(),
            principal: options.principal.clone(),
            scope: options.scope.clone(),
        };
        let home = plan.as_ref().map(|p| p.profile_home().to_owned());
        if self
            .slots
            .keys()
            .any(|k| k.scope == key.scope && k.principal != key.principal)
        {
            return Err("terminal scope belongs to another principal");
        }
        let slot = match self.slots.entry(key) {
            std::collections::btree_map::Entry::Occupied(e) => {
                let existing = &e.get().environment;
                if !registry.owns(existing)
                    || e.get().home != home
                    || existing.initial != options
                    || existing.configured.as_ref() != plan.as_ref().map(|p| &p.settings)
                    || e.get().closing
                {
                    return Err("terminal task already bound");
                }
                e.into_mut()
            }
            std::collections::btree_map::Entry::Vacant(e) => e.insert(Slot {
                environment: if let Some(plan) = plan {
                    registry.create_prepared(plan)?
                } else {
                    registry.create_environment(options)?
                },
                home,
                activity: Instant::now(),
                closing: false,
            }),
        };
        slot.activity = Instant::now();
        Ok(&mut slot.environment)
    }
    pub fn get_active_env(
        &mut self,
        task: &str,
        scope: &Scope,
        principal: Option<&SandboxIdentity>,
    ) -> Option<&mut Environment> {
        let slot = self.slots.get_mut(&Key {
            task: task.into(),
            principal: principal.cloned(),
            scope: scope.clone(),
        })?;
        if slot.closing {
            return None;
        }
        slot.activity = Instant::now();
        Some(&mut slot.environment)
    }
    fn teardown(&mut self, key: &Key, idle: bool, force: bool) -> TerminalResult<bool> {
        let Some(slot) = self.slots.get_mut(key) else {
            return Ok(false);
        };
        if slot.environment.principal != key.principal || slot.environment.scope() != &key.scope {
            return Err("foreign task environment");
        }
        slot.closing = true;
        slot.environment.close(idle, force)?;
        self.slots.remove(key);
        Ok(true)
    }
    pub fn cleanup_vm(
        &mut self,
        task: &str,
        scope: &Scope,
        principal: Option<&SandboxIdentity>,
        force: bool,
    ) -> TerminalResult<bool> {
        if principal.is_some() && !force {
            return Ok(false);
        }
        self.teardown(
            &Key {
                task: task.into(),
                scope: scope.clone(),
                principal: principal.cloned(),
            },
            false,
            force,
        )
    }
    pub fn cleanup_inactive_envs(&mut self, lifetime: Duration) -> Vec<TerminalResult<bool>> {
        let now = Instant::now();
        let mut expired = Vec::new();
        for (k, slot) in &mut self.slots {
            slot.environment.expire_services();
            if slot.environment.active_services() > 0
                || slot.environment.provider.has_running_process(&k.scope)
            {
                slot.activity = now;
                continue;
            }
            if now.saturating_duration_since(slot.activity) > lifetime {
                expired.push(k.clone());
            }
        }
        expired
            .iter()
            .map(|k| self.teardown(k, k.principal.is_some() || k.task.contains(":ws:"), false))
            .collect()
    }
    pub fn cleanup_all_environments(&mut self) -> Vec<TerminalResult<bool>> {
        let keys: Vec<_> = self.slots.keys().cloned().collect();
        keys.iter()
            .map(|k| self.teardown(k, false, false))
            .collect()
    }
}

crate::native::inputs::required! {
    Config {
        cwd,
        env_type,
        timeout,
    }
}
