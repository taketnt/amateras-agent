use super::{process_registry::RegistryResult, remote_common::*};
pub type DaytonaEnvironment = RemoteEnvironment<DaytonaConfig>;
pub const TASK_LABEL: &str = "amateras_task_id";
pub struct DaytonaConfig {
    pub image: String,
    pub cwd: String,
    pub timeout: u64,
    pub cpu: u32,
    pub memory_mb: u32,
    pub disk_mb: u32,
    pub persistent: bool,
    pub task_id: String,
}
pub struct Sandbox<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub task_label: Option<&'a str>,
    pub state: &'a str,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Reuse<'a> {
    Running(&'a str),
    NeedsResume(&'a str),
    Unavailable,
}
impl DaytonaConfig {
    pub fn new(image: &str) -> Self {
        Self {
            image: image.into(),
            cwd: "/home/daytona".into(),
            timeout: 60,
            cpu: 1,
            memory_mb: 5120,
            disk_mb: 10240,
            persistent: true,
            task_id: "default".into(),
        }
    }
    pub fn resources(&self) -> (u32, u32, u32) {
        (
            self.cpu,
            self.memory_mb.div_ceil(1024).max(1),
            self.disk_mb.div_ceil(1024).clamp(1, 10),
        )
    }
    pub fn sandbox_name(&self) -> String {
        format!("amateras-{}", self.task_id)
    }
    /// Candidates must already be scoped to the authenticated host profile.
    pub fn reuse<'a>(&self, inventory: &[Sandbox<'a>]) -> Reuse<'a> {
        if !self.persistent || !valid_id(&self.task_id) {
            return Reuse::Unavailable;
        }
        let name = self.sandbox_name();
        let candidate = inventory.iter().find(|s| s.name == name).or_else(|| {
            inventory
                .iter()
                .find(|s| s.task_label == Some(self.task_id.as_str()))
        });
        let Some(s) = candidate else {
            return Reuse::Unavailable;
        };
        if !valid_id(s.id) || s.task_label.is_some_and(|t| t != self.task_id) {
            return Reuse::Unavailable;
        }
        match s.state.to_ascii_lowercase().as_str() {
            "started" | "running" => Reuse::Running(s.id),
            "stopped" | "archived" => Reuse::NeedsResume(s.id),
            _ => Reuse::Unavailable,
        }
    }
    pub fn resolve_home(&mut self, observed: &str) {
        if matches!(self.cwd.as_str(), "~" | "/home/daytona") {
            self.cwd = if observed.starts_with('/') {
                observed
            } else {
                "/root"
            }
            .into()
        }
    }
}
impl RemoteConfig for DaytonaConfig {
    fn backend(&self) -> Backend {
        Backend::Daytona
    }
    fn task(&self) -> &str {
        &self.task_id
    }
    fn cwd(&self) -> &str {
        &self.cwd
    }
    fn timeout(&self) -> u64 {
        self.timeout
    }
    fn validate(&self) -> RegistryResult<()> {
        if self.cpu == 0 || !valid_image(&self.image) {
            return Err("invalid Daytona resources or image");
        }
        Ok(())
    }
    fn release(&self) -> Release {
        if self.persistent {
            Release::Stop
        } else {
            Release::Delete
        }
    }
}
