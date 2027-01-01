use super::{
    fixture::{json, Value},
    support::Owner,
};
use amateras_agent::tui_gateway::mcp_oauth_sessions::*;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const START: &str = "mcp.servers.oauth.start";
pub const POLL: &str = "mcp.servers.oauth.poll";
pub const CANCEL: &str = "mcp.servers.oauth.cancel";
pub const CALLBACK: &str = "mcp.servers.oauth.callback";
pub const REDIRECT: &str = "http://127.0.0.1:5987/return";
pub const ISSUER: &str = "https://provider.example";
pub const STATE: &str = "expected-state";
pub const ID: &str = "session_000000000000000000000001";
pub fn start() -> Value {
    json!({"name":"demo","client_redirect_uri":REDIRECT})
}
pub fn named(id: &str) -> Value {
    json!({"name":"demo","session_id":id})
}
pub fn session() -> Value {
    named(ID)
}
pub fn callback() -> Value {
    json!({"name":"demo","session_id":ID,"state":STATE,"code":"PRIVATE","iss":ISSUER})
}

#[derive(Default)]
pub struct Report {
    pub starts: usize,
    pub closed: usize,
    pub exchanges: usize,
    pub commits: usize,
    pub polls: usize,
    pub listeners: usize,
    pub plugin: Option<String>,
}
pub type Shared = Arc<Mutex<Report>>;
struct Backend {
    mode: &'static str,
    counts: Shared,
}
struct Attempt {
    mode: &'static str,
    counts: Shared,
    binding: Binding,
    exchanged: bool,
}
impl Provider for Backend {
    fn prepare(&mut self, req: Start<'_>) -> Option<Prepared> {
        let mut report = self.counts.lock().unwrap();
        report.starts += 1;
        let number = report.starts;
        report.plugin = req.binding.plugin.clone();
        assert_eq!(req.config["auth"], "oauth");
        assert_eq!(req.url_deadline + Duration::from_secs(870), req.expires);
        assert_eq!(req.binding.resource, "https://demo.example/mcp");
        if self.mode == "no_url" {
            return None;
        }
        let redirect = match req.client_redirect {
            Some(uri) => uri,
            None => {
                report.listeners += 1;
                "http://localhost:4111/callback"
            }
        };
        let mut url=format!("{ISSUER}/login?client_id=app&response_type=code&state={STATE}&redirect_uri={redirect}&code_challenge_method=S256&code_challenge={}","X".repeat(43));
        let mut issuer = ISSUER;
        let mut id = format!("session_{number:024}");
        match self.mode {
            "issuer" => issuer = "http://invalid.example",
            "url" => url = url.replace("https://", "http://"),
            "userinfo" => url = url.replace("provider.example", "PRIVATE@provider.example"),
            "state" => url = url.replace(STATE, "wrong"),
            "duplicate" => url.push_str("&%73tate=other"),
            "verifier" => url.push_str("&code_verifier=PRIVATE"),
            "fragment" => url.push_str("#PRIVATE"),
            "bad_redirect" => url = url.replace(redirect, "http://localhost:1/else"),
            "bad_method" => url = url.replace("S256", "plain"),
            "bad_challenge" => {
                url.pop();
            }
            "id" => id = "bad".into(),
            "reuse" => id = ID.into(),
            "escaped" => url = url.replace(redirect, "http%3A%2F%2F127.0.0.1%3A5987%2Freturn"),
            _ => {}
        }
        Some(Prepared {
            id,
            state: STATE.into(),
            issuer: issuer.into(),
            auth_url: url,
            redirect: redirect.into(),
            require_issuer: self.mode != "optional",
            worker: Box::new(Attempt {
                mode: self.mode,
                counts: self.counts.clone(),
                binding: req.binding.clone(),
                exchanged: false,
            }),
        })
    }
}
impl Worker for Attempt {
    fn exchange(&mut self, code: &str) -> bool {
        assert_eq!(code, "PRIVATE");
        assert!(!self.exchanged);
        self.exchanged = true;
        self.counts.lock().unwrap().exchanges += 1;
        self.mode != "exchange_fail"
    }
    fn poll(&mut self) -> Progress {
        self.counts.lock().unwrap().polls += 1;
        match self.mode {
            "failed" => Progress::Failed,
            "pending" => Progress::Pending,
            "premature" => Progress::Ready(vec![]),
            "listener" | "wrong_listener" if !self.exchanged => Progress::Redirect(Callback {
                state: if self.mode == "listener" {
                    STATE
                } else {
                    "wrong"
                }
                .into(),
                issuer: Some(ISSUER.into()),
                code: Some("PRIVATE".into()),
                denied: false,
            }),
            _ if self.exchanged => Progress::Ready(
                ["visible", "hidden", "skip", "bad name", "visible"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
            ),
            _ => Progress::Pending,
        }
    }
    fn commit_if_current(&mut self, binding: &Binding, expires: Instant) -> bool {
        assert!(self.exchanged && binding == &self.binding && Instant::now() < expires);
        if self.mode == "conflict" {
            return false;
        }
        self.counts.lock().unwrap().commits += 1;
        true
    }
    fn close(&mut self) {
        self.counts.lock().unwrap().closed += 1;
    }
}
pub fn setup(mode: &'static str) -> (Owner, Shared) {
    let counts = Shared::default();
    let mut owner = Owner::new();
    owner.sessions = Some(Sessions::new(Backend {
        mode,
        counts: counts.clone(),
    }));
    (owner, counts)
}
pub fn opened(mode: &'static str) -> (Owner, Shared) {
    let (mut h, counts) = setup(mode);
    let result = h.ok(START, start());
    assert_eq!(result["session_id"], ID);
    (h, counts)
}
