use super::restart::GATEWAY_SERVICE_RESTART_EXIT_CODE;
use std::path::PathBuf;
pub const POLL_S: u64 = 30;
pub fn tree_predates_runtime(sources: &[PathBuf], defines: impl FnOnce(&[String]) -> bool) -> bool {
    if sources.is_empty() {
        return false;
    }
    let mut texts = Vec::new();
    for path in sources {
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        texts.push(
            String::from_utf8_lossy(&bytes)
                .trim_start_matches('\u{feff}')
                .to_string(),
        );
    }
    !defines(&texts)
}
pub fn downgrade_reason(
    skew: Option<(String, String)>,
    update_in_progress: bool,
    predates: impl FnOnce() -> bool,
) -> Option<String> {
    let (boot, current) = skew?;
    if update_in_progress || !predates() {
        return None;
    }
    Some(format!("This gateway loaded {boot}, but its checkout is now at {current}, a release that predates the gateway runtime. Downgrading is unsupported; stopping so the service manager starts the older release's own gateway."))
}
#[derive(Default)]
pub struct DowngradeWatcher {
    seen: bool,
    stopping: bool,
}
impl DowngradeWatcher {
    pub fn poll(&mut self, running: bool, reason: Option<String>, stop: impl FnOnce(i32, String)) {
        if !running || self.stopping {
            return;
        }
        let Some(reason) = reason else {
            self.seen = false;
            return;
        };
        if self.seen {
            self.stopping = true;
            stop(GATEWAY_SERVICE_RESTART_EXIT_CODE, reason)
        }
        self.seen = true;
    }
}
