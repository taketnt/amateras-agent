//! Profile-scoped browser management. Only the isolated browser host may
//! resolve or launch a listener. Status is a configuration read, never a probe.
use super::{
    contracts::registry::{lookup, v1, Kind},
    method_ctx::Handler,
};
use crate::{
    browser::{
        session::{Session, Sessions},
        session_cdp::{resolve_cdp_override, LiveOverrides},
        session_lifecycle::cleanup_profile_browsers,
        supervisor::SupervisorRegistry,
    },
    gateway::session_controls::AuthorityConnection,
    hermes_cli::cli_browser_gateway::{normalize_cdp_url, DEFAULT_BROWSER_CDP_URL},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub type Reply = Result<Value, Failure>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unmounted,
    Denied,
    Invalid,
    Unavailable,
}
impl Failure {
    pub(super) fn public(self) -> (i32, &'static str) {
        match self {
            Self::Unmounted => (-32601, "unknown_method"),
            Self::Denied => (4001, "permission_denied"),
            Self::Invalid => (4015, "invalid_browser_endpoint"),
            Self::Unavailable => (5031, "browser_unavailable"),
        }
    }
}
pub(super) fn capability(p: &Value) -> &'static str {
    match p["action"].as_str() {
        None | Some("status") => "session:read",
        _ => "session:control",
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    pub subject: String,
    pub profile: String,
    pub home: String,
    pub generation: u64,
    pub local: bool,
    pub manage: bool,
}
#[derive(Default)]
pub struct Browsers {
    pub sessions: Sessions,
    pub endpoints: LiveOverrides,
    supervisors: BTreeMap<String, SupervisorRegistry>,
}
impl Browsers {
    pub fn supervisors(&mut self, home: &str) -> &mut SupervisorRegistry {
        self.supervisors.entry(home.to_owned()).or_default()
    }
    fn reap(&mut self, b: &Binding, backend: &mut impl BrowserHost) {
        let keys = self.sessions.profile_keys(&b.home);
        cleanup_profile_browsers(&mut self.sessions, &b.home, &keys, |session, last| {
            backend.retire(b, session, last)
        });
        if let Some(mut registry) = self.supervisors.remove(&b.home) {
            registry.stop_all();
        }
        backend.flush(b, self.endpoints.generation(&b.home));
    }
}

/// The gateway holds the profile lease throughout the call. Implementations
/// must verify the binding at each effect, including deferred cleanup.
/// No operation may access the user's regular browser.
pub trait BrowserHost {
    fn binding(&self, a: &AuthorityConnection) -> Result<Binding, Failure>;
    /// Read the bound environment and effective config without any network I/O.
    fn configured(&self, b: &Binding) -> (String, String);
    /// Local inventory check only. Unknown listeners must not be contacted.
    fn owns(&self, b: &Binding, url: &str) -> bool;
    /// Read only the approved listener's discovery document without redirects.
    fn discover(
        &mut self,
        b: &Binding,
        origin: &str,
        timeout: Duration,
    ) -> Result<Option<Value>, Failure>;
    /// Start an isolated instance only after host approval. Return its actual
    /// loopback discovery origin (possibly IPv6 or an alternate port).
    fn launch_approved(&mut self, _b: &Binding) -> Result<Option<String>, Failure> {
        Ok(None)
    }
    fn elapsed(&self) -> Duration;
    fn wait(&mut self, duration: Duration);
    fn progress(&mut self, b: &Binding, session: &str, event: Value);
    fn retire(&mut self, b: &Binding, session: Session, last_holder: bool);
    /// Drain cached supervisors and harnesses, fenced to this profile.
    fn flush(&mut self, b: &Binding, generation: u64);
}
pub struct WithBrowser<'a, H, B> {
    pub host: &'a mut H,
    pub backend: &'a mut B,
    pub browsers: &'a mut Browsers,
}

struct Address {
    normalized: String,
    concrete: bool,
    default: bool,
}
impl Address {
    fn parse(raw: &str) -> Result<Self, Failure> {
        if raw.contains(char::is_control) || raw.contains(['?', '#', '\\', '@']) {
            return Err(Failure::Invalid);
        }
        let raw = raw.trim();
        let (normalized, port) = normalize_cdp_url(raw).ok_or(Failure::Invalid)?;
        let rest = raw.split_once("://").map_or(raw, |(_, s)| s);
        let path = rest.split_once('/').map_or("", |(_, tail)| tail);
        let concrete = path.starts_with("devtools/browser/");
        if !concrete && !matches!(path, "" | "json" | "json/version") {
            return Err(Failure::Invalid);
        }
        let default = !concrete
            && port == 9222
            && matches!(
                normalized.as_str(),
                "http://127.0.0.1:9222"
                    | "http://localhost:9222"
                    | "ws://localhost:9222"
                    | "ws://127.0.0.1:9222"
            );
        Ok(Self {
            normalized,
            concrete,
            default,
        })
    }
    fn public(&self) -> &str {
        self.normalized
            .split("/devtools/")
            .next()
            .unwrap_or_default()
    }
}
struct Request<'a> {
    actor: &'a AuthorityConnection,
    binding: Binding,
    session: Option<&'a str>,
    messages: Vec<String>,
}
impl<H: Handler, B: BrowserHost> WithBrowser<'_, H, B> {
    fn current(&self, r: &Request<'_>) -> Result<(), Failure> {
        if self.backend.binding(r.actor)? != r.binding
            || r.session
                .is_some_and(|s| self.host.owner(r.actor, s).is_err())
        {
            return Err(Failure::Denied);
        }
        Ok(())
    }
    fn announce(&mut self, r: &mut Request<'_>, message: &str, error: bool) -> Result<(), Failure> {
        self.current(r)?;
        r.messages.push(message.into());
        if let Some(s) = r.session {
            let event = json!({"message":message,"level":if error{"error"}else{"info"}});
            lookup(Kind::Event, "browser.progress")
                .ok_or(Failure::Unavailable)?
                .check_input(&event)
                .map_err(|_| Failure::Unavailable)?;
            self.backend.progress(&r.binding, s, event);
        }
        Ok(())
    }
    fn status(&self, r: &Request<'_>) -> Reply {
        let home = &r.binding.home;
        let (env, cfg) = if self.browsers.endpoints.live(home).is_some() {
            Default::default()
        } else {
            self.backend.configured(&r.binding)
        };
        let address = self
            .browsers
            .endpoints
            .configured(home, &env, &cfg)
            .and_then(|s| Address::parse(s).ok());
        Ok(json!({"connected":address.is_some(),"url":address.as_ref().map_or("",Address::public)}))
    }
    fn probe(
        &mut self,
        r: &Request<'_>,
        origin: &str,
        timeout: Duration,
    ) -> Result<Option<String>, Failure> {
        self.current(r)?;
        if !self.backend.owns(&r.binding, origin) {
            return Ok(None);
        }
        let Some(doc) = self.backend.discover(&r.binding, origin, timeout)? else {
            return Ok(None);
        };
        self.current(r)?;
        let endpoint = resolve_cdp_override(origin, Some(&doc)).ok_or(Failure::Unavailable)?;
        if !self.backend.owns(&r.binding, &endpoint) {
            return Err(Failure::Denied);
        }
        Ok(Some(endpoint))
    }
    fn local_default(&mut self, r: &mut Request<'_>) -> Result<Option<String>, Failure> {
        for origin in [DEFAULT_BROWSER_CDP_URL, "http://[::1]:9222"] {
            if let Some(endpoint) = self.probe(r, origin, Duration::from_secs(2))? {
                self.announce(r, "An isolated browser is already running.", false)?;
                return Ok(Some(endpoint));
            }
        }
        self.announce(
            r,
            "Checking whether an isolated browser can be started.",
            false,
        )?;
        self.current(r)?;
        let Some(origin) = self.backend.launch_approved(&r.binding)? else {
            return Ok(None);
        };
        let addr = Address::parse(&origin).map_err(|_| Failure::Unavailable)?;
        if addr.concrete {
            return Err(Failure::Unavailable);
        }
        let start = self.backend.elapsed();
        let budget = Duration::from_secs(10);
        // The attempt bound also protects hosts whose monotonic clock stalls.
        for _ in 0..20 {
            let left = budget.saturating_sub(self.backend.elapsed().saturating_sub(start));
            if left.is_zero() {
                break;
            }
            let endpoint = self.probe(r, &addr.normalized, left.min(Duration::from_secs(1)))?;
            let left = budget.saturating_sub(self.backend.elapsed().saturating_sub(start));
            if left.is_zero() {
                break;
            }
            if endpoint.is_some() {
                self.announce(r, "The isolated browser is ready.", false)?;
                return Ok(endpoint);
            }
            self.current(r)?;
            self.backend.wait(left.min(Duration::from_millis(500)));
        }
        Ok(None)
    }
    fn replace(&mut self, r: &Request<'_>, endpoint: Option<&str>) -> Result<(), Failure> {
        self.current(r)?;
        let b = &r.binding;
        if endpoint.is_some_and(|s| !self.backend.owns(b, s)) {
            return Err(Failure::Denied);
        }
        self.browsers.reap(b, self.backend);
        self.current(r)?;
        self.browsers
            .endpoints
            .set(&b.home, endpoint, |_, url| self.backend.owns(b, url))
            .ok_or(Failure::Denied)?;
        self.browsers.reap(b, self.backend);
        Ok(())
    }
    fn connect(&mut self, r: &mut Request<'_>, raw: Option<&str>) -> Reply {
        let input = raw
            .filter(|s| !s.is_empty() && !s.bytes().all(|b| b == b' '))
            .unwrap_or(DEFAULT_BROWSER_CDP_URL);
        let address = Address::parse(input)?;
        let endpoint = if address.concrete {
            address.normalized
        } else if address.default {
            let Some(endpoint) = self.local_default(r)? else {
                self.announce(
                    r,
                    "Browser not connected. Start an isolated browser and retry.",
                    true,
                )?;
                return Ok(
                    json!({"connected":false,"url":DEFAULT_BROWSER_CDP_URL,"messages":r.messages}),
                );
            };
            endpoint
        } else {
            self.probe(r, &address.normalized, Duration::from_secs(2))?
                .ok_or(Failure::Unavailable)?
        };
        let public = Address::parse(&endpoint)?;
        self.replace(r, Some(&endpoint))?;
        let mut result = json!({"connected":true,"url":public.public()});
        if !r.messages.is_empty() {
            result["messages"] = json!(r.messages);
        }
        Ok(result)
    }
}
impl<H: Handler, B: BrowserHost> Handler for WithBrowser<'_, H, B> {
    super::method_ctx::mounted!(host);
    fn browser_manage(&mut self, a: &AuthorityConnection, p: &Value) -> Reply {
        let cap = capability(p);
        a.authorize("session:read", p)
            .and_then(|_| a.authorize(cap, p))
            .map_err(|_| Failure::Denied)?;
        let spec = v1("browser.manage").ok_or(Failure::Unmounted)?;
        spec.check_input(p).map_err(|_| Failure::Invalid)?;
        let session = if p["session_id"].is_null() {
            None
        } else {
            let s = a.session(p, cap).map_err(|_| Failure::Denied)?;
            self.host.owner(a, s).map_err(|_| Failure::Denied)?;
            Some(s)
        };
        let binding = self.backend.binding(a)?;
        if binding.subject != a.subject()
            || binding.profile != a.profile()
            || binding.home.trim().is_empty()
            || (cap == "session:control" && (!binding.local || !binding.manage))
        {
            return Err(Failure::Denied);
        }
        let mut r = Request {
            actor: a,
            binding,
            session,
            messages: vec![],
        };
        let result = match p["action"].as_str().unwrap_or("status") {
            "status" => self.status(&r)?,
            "connect" => self.connect(&mut r, p["url"].as_str())?,
            "disconnect" => {
                self.replace(&r, None)?;
                json!({"connected":false})
            }
            _ => return Err(Failure::Invalid),
        };
        self.current(&r)?;
        spec.check_output(&result)
            .map_err(|_| Failure::Unavailable)?;
        Ok(result)
    }
}
