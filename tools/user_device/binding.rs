use super::routes::{DeviceRoute, MachineShell};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Default)]
pub struct ProcessOwner {
    pub task: Option<String>,
    pub machine: Option<String>,
}
impl ProcessOwner {
    pub fn bind_process_owner(&self, task: Option<&str>, machine: Option<&str>) -> Self {
        Self {
            task: task
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| self.task.clone()),
            machine: machine
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| self.machine.clone()),
        }
    }
}
#[derive(Default)]
pub struct TurnBindings(BTreeMap<(String, String), Arc<DeviceRoute>>);
impl TurnBindings {
    pub fn bind_turn_route(&mut self, binding: DeviceRoute) -> Arc<DeviceRoute> {
        let binding = Arc::new(binding);
        self.0.insert(
            (binding.profile().into(), binding.task_id().into()),
            binding.clone(),
        );
        binding
    }
    pub fn unbind_turn_route(&mut self, token: &Arc<DeviceRoute>) {
        let key = (token.profile().into(), token.task_id().into());
        if self.0.get(&key).is_some_and(|v| Arc::ptr_eq(v, token)) {
            self.0.remove(&key);
        }
    }
    pub fn route_for_task(&self, profile: &str, task: &str, alias: &str) -> Option<&DeviceRoute> {
        if task.is_empty() {
            return None;
        }
        [task, alias]
            .into_iter()
            .find_map(|t| self.0.get(&(profile.into(), t.into())).map(Arc::as_ref))
    }
}
pub fn device_env_key(route: &DeviceRoute, alias: &str) -> String {
    format!("user-device:{}:{alias}", route.device_id())
}
pub fn ssh_machine_env_key(machine: &str, alias: &str) -> String {
    format!("ssh-machine:{machine}:{alias}")
}
pub fn ssh_machine_shell_chain(
    env: &str,
    owners: &[String],
    cwds: &mut BTreeMap<String, String>,
) -> Vec<String> {
    let chain: Vec<_> = owners
        .iter()
        .map(|task| format!("ssh-child:{}:{env}:{task}", env.chars().count()))
        .collect();
    if let Some(first) = chain.first().filter(|s| !cwds.contains_key(*s)) {
        let inherited = chain
            .iter()
            .skip(1)
            .map(String::as_str)
            .chain([env])
            .find_map(|task| cwds.get(task).filter(|s| !s.is_empty()).cloned());
        if let Some(cwd) = inherited {
            cwds.insert(first.clone(), cwd);
        }
    }
    chain
}
pub fn bind_machine_shell(
    env: &str,
    owners: &[String],
    cwds: &mut BTreeMap<String, String>,
) -> MachineShell {
    let chain = ssh_machine_shell_chain(env, owners, cwds);
    let cwd = cwds
        .get(chain.first().map_or(env, String::as_str))
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "~".into());
    MachineShell {
        env_task: env.into(),
        chain,
        cwd,
    }
}
