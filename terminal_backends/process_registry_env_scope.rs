//! Use the environment instance identity, not a reusable shared container name, for teardown.
use super::process_registry::{Checkpoint, Exit, ProcessHost, ProcessRegistry, RegistryResult};
use std::collections::BTreeMap;
#[derive(Clone, PartialEq, Eq)]
pub struct Environment {
    pub sandbox: String,
    pub key: String,
    pub generation: u64,
}
#[derive(Default)]
pub struct EnvironmentBindings(BTreeMap<(String, u64), Environment>);
impl EnvironmentBindings {
    pub fn bind(&mut self, row: &Checkpoint, env: &Environment) -> RegistryResult<()> {
        if env.generation == 0
            || row.key.generation == 0
            || env.key.is_empty()
            || row.owner.sandbox_key != env.sandbox
            || !row.running()
        {
            return Err("invalid environment binding");
        }
        let k = (row.key.id.clone(), row.key.generation);
        if self.0.get(&k).is_some_and(|old| old != env) {
            return Err("environment already bound");
        }
        self.0.insert(k, env.clone());
        Ok(())
    }
    fn instance(&self, row: &Checkpoint) -> Option<&Environment> {
        self.0.get(&(row.key.id.clone(), row.key.generation))
    }
    pub fn has_running_in_env<H: ProcessHost>(
        &self,
        registry: &ProcessRegistry<H>,
        env: &Environment,
    ) -> bool {
        registry.rows.values().any(|row| {
            row.running()
                && row.owner.sandbox_key == env.sandbox
                && self
                    .instance(row)
                    .map_or_else(|| row.task_id == env.key, |existing| existing == env)
        })
    }
    /// The host must attest that this exact instance was closed and its children were stopped.
    pub fn settle_env_closed<H: ProcessHost>(
        &mut self,
        registry: &mut ProcessRegistry<H>,
        env: &Environment,
        confirmed: impl FnOnce(&Environment) -> bool,
    ) -> RegistryResult<usize> {
        if !confirmed(env) {
            return Ok(0);
        }
        let ids: Vec<_> = registry
            .rows
            .iter()
            .filter(|(_, r)| r.running() && self.instance(r) == Some(env))
            .map(|(k, _)| k.clone())
            .collect();
        for id in &ids {
            let mut row = registry.rows[id].clone();
            row.exit = Some(Exit {
                code: Some(-1),
                reason: "lost".into(),
                source: Some("env_closed".into()),
            });
            row.input = crate::tools::process_registry_stdin::InputKind::Closed;
            registry.host.save(&row)?;
            self.0.remove(&(id.clone(), row.key.generation));
            registry.wait_policy.forget(id);
            if row.notify_on_complete {
                registry.publish(&row, false);
            }
            registry.rows.insert(id.clone(), row);
        }
        Ok(ids.len())
    }
}
