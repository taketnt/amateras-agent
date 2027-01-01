use super::launcher::BrowserApproval;
use serde_json::json;
use std::path::{Path, PathBuf};
pub fn state_dir(home: &Path) -> PathBuf {
    home.join("cache/browser-use/lightpanda")
}
pub fn merge_sane_path(existing: &[PathBuf], installed: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut paths: Vec<_> = existing
        .iter()
        .filter(|p| p.is_absolute())
        .cloned()
        .collect();
    for dir in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
    ] {
        let p = PathBuf::from(dir);
        if !paths.contains(&p) && installed(&p) {
            paths.push(p);
        }
    }
    paths
}
pub fn find_lightpanda_binary(
    paths: &[PathBuf],
    approved: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    paths
        .iter()
        .filter(|p| p.is_absolute())
        .map(|p| p.join("lightpanda"))
        .find(|p| approved(p))
}
pub struct LightpandaServer {
    pub session: String,
    pub process: super::launcher_holders::Process,
    pub port: u16,
}
impl LightpandaServer {
    pub fn cdp_url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }
    pub fn is_alive(&self, current: &super::launcher_holders::Process) -> bool {
        self.port > 0 && self.process.valid() && self.process == *current
    }
}
pub fn launch_lightpanda<T>(
    approval: &mut BrowserApproval<'_>,
    session: &str,
    binary: &Path,
    port: u16,
    host: impl FnOnce(&[String]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if cfg!(windows)
        || session.trim().is_empty()
        || port == 0
        || !binary.is_absolute()
        || binary.file_name().and_then(|p| p.to_str()) != Some("lightpanda")
    {
        return Err("invalid Lightpanda target");
    }
    let args = vec![
        binary.to_str().ok_or("invalid executable")?.to_string(),
        "serve".into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--block-private-networks".into(),
    ];
    approval.gate.authorize(
        approval.ctx,
        "browser_launch",
        &json!({"session":session,"argv":args}),
    )?;
    host(&args)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PATH", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        owner_pid,
        pid,
        port,
        start_time,
    }
}

pub const READY_TIMEOUT_S: f64 = 10.0;
pub const POLL_INTERVAL_S: f64 = 0.1;
pub const STDERR_TAIL_LIMIT: usize = 2000;

crate::native::inputs::selectors! {
    @module membership;
    Cmdline {
        serve ["serve"],
    }
}
