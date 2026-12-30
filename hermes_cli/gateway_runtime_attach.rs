//! Client attach using a locally authorized discovery and bootstrap host.
use super::gateway_lock_repair::Decision;
use crate::gateway::{
    control_socket::PeerSubject, drain_control::RESTART_WAIT_REASON, runtime_bootstrap::TicketStore,
};
pub use amateras_terminal::attach;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const DISCOVER_TIMEOUT: f64 = 5.0;
pub const SERVICE_SESSION_START_WARNING: &str = "Elevated Windows session 0. Start Amateras from a normal desktop session, then attach without --start.";
pub const CLIENT_LAUNCH_ENV: &[&str] = &[
    "AMATERAS_MODEL",
    "AMATERAS_INFERENCE_MODEL",
    "AMATERAS_TUI_PROVIDER",
    "AMATERAS_INFERENCE_PROVIDER",
    "AMATERAS_TUI_TOOLSETS",
    "AMATERAS_TUI_SKILLS",
    "AMATERAS_CWD",
    "TERMINAL_CWD",
    "AMATERAS_YOLO",
    "AMATERAS_ACCEPT_HOOKS",
    "AMATERAS_TUI_CHECKPOINTS",
    "AMATERAS_TUI_PASS_SESSION_ID",
    "AMATERAS_KANBAN_BOARD",
    "AMATERAS_TUI_CLIENT_ENV",
];

pub fn windows_service_session(session: Option<u32>, elevated: Option<bool>) -> bool {
    session == Some(0) && elevated == Some(true)
}

pub fn scrub_client_launch_env(env: &mut BTreeMap<String, String>) {
    env.retain(|key, _| {
        !CLIENT_LAUNCH_ENV
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
    });
}

#[derive(Clone)]
pub struct Endpoint {
    pub profile_id: String,
    pub instance_id: String,
    pub authority_epoch: u64,
    pub runtime_protocol: u64,
    pub api_origin: String,
    pub supervisor: String,
    pub capabilities: BTreeSet<String>,
    pub control_home: Option<PathBuf>,
    pub code_sha: Option<String>,
    pub sessions_only: bool,
}

impl Endpoint {
    pub fn payload(&self) -> Value {
        let mut v = json!({
            "profile_id": self.profile_id, "instance_id": self.instance_id,
            "authority_epoch": self.authority_epoch, "runtime_protocol": self.runtime_protocol,
            "api_origin": self.api_origin, "supervisor": self.supervisor,
            "capabilities": self.capabilities, "control_home": self.control_home,
            "code_sha": self.code_sha,
        });
        if self.sessions_only {
            v["sessions_only"] = json!(true);
        }
        v
    }
}

#[derive(Default)]
pub struct GatewayDiscovery {
    pub state: String,
    pub reason_code: String,
    /// Only public diagnostics supplied by the host.
    pub detail: String,
    pub endpoint: Option<Endpoint>,
}

impl GatewayDiscovery {
    pub fn attachable(&self) -> bool {
        self.endpoint.is_some()
            && (self.state == "ready"
                || self.state == "draining" && self.reason_code == RESTART_WAIT_REASON)
    }
}

pub fn failure_message(receipt: &GatewayDiscovery) -> String {
    let reason = if receipt.reason_code.is_empty() {
        "not ready"
    } else {
        &receipt.reason_code
    };
    let mut head = format!("gateway {}: {reason}", receipt.state);
    if receipt.detail.is_empty() {
        return head;
    }
    if reason == "runtime_exited" {
        return format!("{head}\n{}", receipt.detail);
    }
    for line in super::input_sanitize::logical_lines(&receipt.detail)
        .map(|line| line.trim_matches(super::input_sanitize::whitespace))
        .filter(|s| !s.is_empty())
    {
        head.push_str(&format!("\ngateway {}: {line}", receipt.state));
    }
    head
}

#[derive(Debug)]
pub struct TicketUnavailable {
    pub reason: &'static str,
    pub detail: Option<String>,
}

impl TicketUnavailable {
    pub fn new(reason: &'static str, public_detail: Option<&str>) -> Self {
        Self {
            reason,
            detail: public_detail.map(|s| s.chars().take(500).collect()),
        }
    }
}

impl std::fmt::Display for TicketUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ticket_unavailable: {}", self.reason)
    }
}

impl std::error::Error for TicketUnavailable {}

/// Single use, intentionally without Debug, Display or Clone.
pub struct Ticket(String);

impl Ticket {
    pub fn into_secret(self) -> String {
        self.0
    }
}

pub struct GatewayAttach {
    pub receipt: GatewayDiscovery,
    pub ticket: Option<Ticket>,
}

/// The host verifies the local peer and binds its grant to this exact runtime
/// instance, profile, purpose and scope. No credentials travel between providers.
pub trait Host {
    #[cfg(not(unix))]
    fn secure_random(&self, bytes: &mut [u8; 32]) -> std::io::Result<()>;
    fn run_elsewhere_verdict(&self, home: &Path) -> Option<GatewayDiscovery>;
    fn may_repair(&self, home: &Path) -> bool;
    fn resolve(&self, home: &Path, decision: Decision) -> Result<PathBuf, TicketUnavailable>;
    fn discover(&self, home: &Path, timeout: f64, decision: Decision) -> GatewayDiscovery;
    fn ensure(
        &self,
        home: &Path,
        timeout: f64,
        idle_exit: bool,
        decision: Decision,
    ) -> GatewayDiscovery;
    fn authorize_grant(
        &self,
        home: &Path,
        endpoint: &Endpoint,
        purpose: &str,
        scope: &str,
    ) -> Result<(&TicketStore, &PeerSubject), TicketUnavailable>;
}

pub fn mint_ticket(
    host: &dyn Host,
    home: &Path,
    endpoint: &Endpoint,
    purpose: &str,
    scope: &str,
) -> Result<Ticket, TicketUnavailable> {
    if !matches!(
        purpose,
        "interactive" | "native-http" | "native-profile-create" | "native-profile-registry"
    ) || !(scope == "profile" || scope == "host" && purpose == "interactive")
    {
        return Err(TicketUnavailable::new("invalid_grant", None));
    }
    let (store, peer) = host.authorize_grant(home, endpoint, purpose, scope)?;
    let request = json!({
        "profile_id":endpoint.profile_id,"instance_id":endpoint.instance_id,
        "purpose":purpose,"scope":scope,
    });
    #[cfg(unix)]
    let issued = store.mint(peer, &request);
    #[cfg(not(unix))]
    let issued = store.mint_with(peer, &request, |bytes| host.secure_random(bytes));
    issued
        .map(Ticket)
        .map_err(|reason| TicketUnavailable::new(reason, None))
}

pub fn attach_gateway(
    host: &dyn Host,
    home: &Path,
    start: bool,
    recover: bool,
    timeout: f64,
) -> Result<GatewayAttach, TicketUnavailable> {
    if let Some(receipt) = host.run_elsewhere_verdict(home) {
        return Ok(GatewayAttach {
            receipt,
            ticket: None,
        });
    }
    if !timeout.is_finite() || timeout <= 0.0 {
        return Err(TicketUnavailable::new("invalid_timeout", None));
    }
    let (profile, receipt) = Decision::default().lock_decision(
        || host.may_repair(home),
        |decision| {
            let profile = host.resolve(home, decision)?;
            let mut receipt = if start {
                host.ensure(&profile, timeout, true, decision)
            } else {
                host.discover(&profile, timeout.min(DISCOVER_TIMEOUT), decision)
            };
            if !start && recover && !receipt.attachable() {
                receipt = host.ensure(&profile, timeout, true, decision);
            }
            Ok::<_, TicketUnavailable>((profile, receipt))
        },
    )?;
    let ticket = match receipt.endpoint.as_ref() {
        Some(ep) if receipt.attachable() => {
            Some(mint_ticket(host, &profile, ep, "interactive", "profile")?)
        }
        _ => None,
    };
    Ok(GatewayAttach { receipt, ticket })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_and_format() {
        let mut env = BTreeMap::from([
            ("AMATERAS_KANBAN_BOARD".into(), "a".into()),
            ("TERMINAL_CWD".into(), "b".into()),
            ("PATH".into(), "c".into()),
        ]);
        scrub_client_launch_env(&mut env);
        assert_eq!(env.len(), 1);
        let r = GatewayDiscovery {
            state: "absent".into(),
            detail: " first\n\n second ".into(),
            ..Default::default()
        };
        assert_eq!(
            failure_message(&r),
            "gateway absent: not ready\ngateway absent: first\ngateway absent: second"
        );
        assert!(!r.attachable());
        assert!(!windows_service_session(None, Some(true)));
    }
}

#[test]
fn attach_details_keep_each_verdict_on_its_own_line() {
    let mut r = GatewayDiscovery {
        state: "absent".into(),
        detail: "first\rnext\u{2028}third\r\n".into(),
        ..Default::default()
    };
    assert_eq!(failure_message(&r),"gateway absent: not ready\ngateway absent: first\ngateway absent: next\ngateway absent: third");
    r.reason_code = "runtime_exited".into();
    assert_eq!(
        failure_message(&r),
        format!("gateway absent: runtime_exited\n{}", r.detail)
    );
}
