//! An externally hosted OAuth attempt. No token, authorization code, receiver or network client.
use crate::tools::mcp::transport::valid_name;
use std::{collections::BTreeMap, time::Instant};

pub fn validate_client_redirect_uri(uri: &str) -> Result<String, &'static str> {
    let bad = "invalid loopback redirect";
    let uri = uri.trim();
    if uri.contains(['@', '\\', '?', '#', '%']) || !uri.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(bad);
    }
    let (scheme, rest) = uri.split_once("://").ok_or(bad)?;
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(bad);
    }
    let (address, path) = rest.split_once('/').unwrap_or((rest, "callback"));
    let (host, port) = address.rsplit_once(':').ok_or(bad)?;
    let host = host.to_ascii_lowercase();
    if !matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
        || !port.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(bad);
    }
    let port = port.parse::<u16>().ok().filter(|p| *p > 0).ok_or(bad)?;
    if path.split('/').any(|s| matches!(s, "." | "..")) {
        return Err(bad);
    }
    Ok(format!("http://{host}:{port}/{path}"))
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Waiting,
    Committed,
    Canceled,
    Expired,
    Failed,
}
struct Attempt {
    id: String,
    deadline: Instant,
    phase: Phase,
}
#[derive(Default)]
pub struct Attempts {
    active: BTreeMap<(String, String), Attempt>,
    seen: std::collections::BTreeSet<(String, String, String)>,
}
pub trait OAuthHost {
    /// The host must atomically check its local attempt, authorization, generation and deadline before commit.
    fn commit_if_current(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        deadline: Instant,
    ) -> Result<(), &'static str>;
}
impl Attempts {
    pub fn begin(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        if profile.is_empty() || !valid_name(server) || !valid_name(id) || deadline <= now {
            return Err("invalid attempt");
        }
        let key = (profile.to_string(), server.to_string());
        if self
            .active
            .get(&key)
            .is_some_and(|v| v.phase == Phase::Waiting && now < v.deadline)
        {
            return Err("attempt active");
        }
        if !self.seen.insert((profile.into(), server.into(), id.into())) {
            return Err("replayed attempt");
        }
        self.active.insert(
            key,
            Attempt {
                id: id.into(),
                deadline,
                phase: Phase::Waiting,
            },
        );
        Ok(())
    }
    fn get(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        now: Instant,
    ) -> Result<&mut Attempt, &'static str> {
        let flow = self
            .active
            .get_mut(&(profile.into(), server.into()))
            .filter(|a| a.id == id)
            .ok_or("stale attempt")?;
        if now >= flow.deadline && flow.phase == Phase::Waiting {
            flow.phase = Phase::Expired
        }
        Ok(flow)
    }
    pub fn phase(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        now: Instant,
    ) -> Result<Phase, &'static str> {
        Ok(self.get(profile, server, id, now)?.phase)
    }
    pub fn cancel_attempt(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        now: Instant,
    ) -> Result<bool, &'static str> {
        let flow = self.get(profile, server, id, now)?;
        if flow.phase == Phase::Waiting {
            flow.phase = Phase::Canceled
        }
        Ok(flow.phase == Phase::Committed)
    }
    pub fn commit(
        &mut self,
        profile: &str,
        server: &str,
        id: &str,
        now: Instant,
        host: &mut impl OAuthHost,
    ) -> Result<(), &'static str> {
        let flow = self.get(profile, server, id, now)?;
        if flow.phase != Phase::Waiting {
            return Err("attempt closed");
        }
        flow.phase = Phase::Failed;
        host.commit_if_current(profile, server, id, flow.deadline)?;
        flow.phase = Phase::Committed;
        Ok(())
    }
}
#[test]
fn expiry_and_loopback() {
    assert!(validate_client_redirect_uri("http://localhost:0").is_err());
    assert!(validate_client_redirect_uri("http://localhost:80@evil:80").is_err());
    assert_eq!(
        validate_client_redirect_uri("http://[::1]:8080").unwrap(),
        "http://[::1]:8080/callback"
    );
    let mut a = Attempts::default();
    let t = Instant::now();
    let end = t + std::time::Duration::from_secs(2);
    a.begin("a", "s", "id", t, end).unwrap();
    assert_eq!(a.phase("a", "s", "id", end), Ok(Phase::Expired));
    assert!(a.phase("b", "s", "id", t).is_err());
    assert!(a.begin("a", "s", "id", t, end).is_err());
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("SSH_CLIENT", InputType::Text, None),
        Input::new("SSH_TTY", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        url,
        oauth,
        headers,
        auth,
    }
}

crate::native::records::record! {
    pub struct OAuthAttempt {
        auth_url: String,
        flow: serde_json::Value,
        detail: String => "",
    }
}

crate::native::failure::named! {
    AttemptCanceled: ["RuntimeError", "Exception"],
}
