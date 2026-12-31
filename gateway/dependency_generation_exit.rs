//! Restart only after two observations and a final owner-side idle check.
use super::restart::GATEWAY_SERVICE_RESTART_EXIT_CODE;
pub const POLL_S: u64 = 30;
#[derive(Default)]
pub struct Activity {
    pub sockets: usize,
    pub clients: usize,
    pub attaching: bool,
    pub draining: bool,
    pub running: bool,
    pub agent_work: bool,
    pub api_workers: bool,
    pub buffered: bool,
    pub background: bool,
    pub terminal: bool,
    pub mcp_signin: bool,
    pub approval: bool,
    pub cron: bool,
    pub ledger: bool,
    pub profile_starting: bool,
    pub store_busy: bool,
}
pub fn restart_blocker(a: &Activity) -> Option<String> {
    if a.sockets > 0 {
        return Some(format!("{} WebSocket(s) open", a.sockets));
    }
    if a.clients > 0 {
        return Some(format!("{} client(s) attached", a.clients));
    }
    [
        (a.attaching, "client attaching"),
        (a.draining || !a.running, "already stopping"),
        (a.agent_work || a.api_workers, "agent work in flight"),
        (a.buffered, "message waiting for a turn"),
        (a.background, "background work in flight"),
        (a.terminal, "host terminal open"),
        (a.mcp_signin, "MCP sign-in in progress"),
        (a.approval, "approval pending"),
        (a.cron, "cron job running"),
        (a.ledger, "ledger busy"),
        (a.profile_starting, "profile starting"),
        (a.store_busy, "store busy"),
    ]
    .into_iter()
    .find_map(|(busy, msg)| busy.then(|| msg.to_owned()))
}
#[derive(Default)]
pub struct GenerationWatcher {
    seen: bool,
    stopping: bool,
    pub waiting_on: Option<String>,
}
impl GenerationWatcher {
    pub fn arm(supervised_child: &str) -> Option<Self> {
        matches!(
            supervised_child.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
        .then(Self::default)
    }
    pub fn poll(
        &mut self,
        mut reason: impl FnMut() -> Option<String>,
        mut probe: impl FnMut() -> Result<Activity, String>,
        restart: impl FnOnce(i32, String),
    ) {
        if self.stopping {
            return;
        }
        let Some(why) = reason() else {
            self.seen = false;
            self.waiting_on = None;
            return;
        };
        if !self.seen {
            self.seen = true;
            return;
        }
        for _ in 0..2 {
            self.waiting_on = match probe() {
                Ok(activity) => restart_blocker(&activity),
                Err(e) => Some(format!("probe failed ({e})")),
            };
            if self.waiting_on.is_some() {
                return;
            }
        }
        if reason().is_some() {
            self.stopping = true;
            restart(GATEWAY_SERVICE_RESTART_EXIT_CODE, format!("Gateway: {why}"))
        } else {
            self.seen = false
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_S6_SUPERVISED_CHILD",
        InputType::Text,
        None,
    )]
};
