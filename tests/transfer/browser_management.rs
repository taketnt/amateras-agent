use super::{
    client::{link, rpc, AuthorityConnection, Host},
    fixture::{json, root, Value},
};
pub use amateras_agent::{browser::session::Session, tui_gateway::methods_browser::*};
use std::{
    cell::Cell,
    collections::{BTreeSet, VecDeque},
    time::Duration,
};
pub const METHOD: &str = "browser.manage";
pub const HOME: &str = "home-key";
pub const V4: &str = "http://127.0.0.1:9222";
pub const V6: &str = "http://[::1]:9222";
pub const ALT: &str = "http://127.0.0.1:9431";
pub const WS: &str = "ws://127.0.0.1:9222/devtools/browser/private-id";
pub const OTHER: &str = "ws://127.0.0.1:9431/devtools/browser/other-id";
pub struct Backend {
    pub binding: Binding,
    pub env: String,
    pub config: String,
    pub reads: Cell<usize>,
    pub checks: Cell<usize>,
    pub revoke_at: usize,
    pub owned: BTreeSet<String>,
    pub probes: Vec<(String, Duration)>,
    pub replies: VecDeque<Result<Option<Value>, Failure>>,
    pub launched: Result<Option<String>, Failure>,
    pub launches: usize,
    pub events: Vec<(String, Value)>,
    pub retired: Vec<(String, bool)>,
    pub flushes: Vec<(String, u64)>,
    pub now: Duration,
    pub cost: Duration,
    pub waits: Vec<Duration>,
    pub stalled: bool,
    pub revoke_on_flush: bool,
    pub lose_on_flush: bool,
}
impl BrowserHost for Backend {
    fn binding(&self, _: &AuthorityConnection) -> Result<Binding, Failure> {
        let n = self.checks.get() + 1;
        self.checks.set(n);
        let mut b = self.binding.clone();
        if n >= self.revoke_at {
            b.generation += 1;
        }
        Ok(b)
    }
    fn configured(&self, b: &Binding) -> (String, String) {
        assert_eq!(b.home, HOME);
        self.reads.set(self.reads.get() + 1);
        (self.env.clone(), self.config.clone())
    }
    fn owns(&self, b: &Binding, url: &str) -> bool {
        assert_eq!(b.home, HOME);
        self.owned.contains(url)
    }
    fn discover(
        &mut self,
        b: &Binding,
        url: &str,
        timeout: Duration,
    ) -> Result<Option<Value>, Failure> {
        assert!(self.owns(b, url));
        self.probes.push((url.into(), timeout));
        self.now += self.cost;
        self.replies.pop_front().unwrap_or(Ok(None))
    }
    fn launch_approved(&mut self, b: &Binding) -> Result<Option<String>, Failure> {
        assert_eq!(b.home, HOME);
        self.launches += 1;
        self.launched.clone()
    }
    fn elapsed(&self) -> Duration {
        self.now
    }
    fn wait(&mut self, d: Duration) {
        self.waits.push(d);
        if !self.stalled {
            self.now += d;
        }
    }
    fn progress(&mut self, b: &Binding, s: &str, v: Value) {
        assert_eq!(b.home, HOME);
        self.events.push((s.into(), v));
    }
    fn retire(&mut self, b: &Binding, s: Session, last: bool) {
        assert_eq!(b.home, HOME);
        self.retired.push((s.name, last));
    }
    fn flush(&mut self, b: &Binding, g: u64) {
        self.flushes.push((b.home.clone(), g));
        if self.revoke_on_flush {
            self.binding.generation += 1;
        }
        if self.lose_on_flush {
            self.owned.clear();
        }
    }
}
pub struct App {
    pub host: Host,
    pub backend: Backend,
    pub browsers: Browsers,
}
pub fn setup() -> App {
    App {
        host: Host::default(),
        backend: Backend {
            binding: Binding {
                subject: "owner".into(),
                profile: "work".into(),
                home: HOME.into(),
                generation: 1,
                local: true,
                manage: true,
            },
            env: String::new(),
            config: String::new(),
            reads: Cell::new(0),
            checks: Cell::new(0),
            revoke_at: usize::MAX,
            owned: BTreeSet::new(),
            probes: vec![],
            replies: VecDeque::new(),
            launched: Ok(None),
            launches: 0,
            events: vec![],
            retired: vec![],
            flushes: vec![],
            now: Duration::ZERO,
            cost: Duration::ZERO,
            waits: vec![],
            stalled: false,
            revoke_on_flush: false,
            lose_on_flush: false,
        },
        browsers: Browsers::default(),
    }
}
pub fn connect(url: &str) -> Value {
    json!({"action":"connect","url":url})
}
pub fn disconnect() -> Value {
    json!({"action":"disconnect"})
}
pub fn scoped(mut p: Value) -> Value {
    p["session_id"] = json!(root());
    p
}
pub fn session(name: &str, launcher: &str, generation: u64) -> Session {
    Session {
        name: name.into(),
        launcher_key: launcher.into(),
        generation,
        metadata: json!({}),
        last_activity: 1.,
    }
}
impl App {
    pub fn mount(&mut self) -> WithBrowser<'_, Host, Backend> {
        WithBrowser {
            host: &mut self.host,
            backend: &mut self.backend,
            browsers: &mut self.browsers,
        }
    }
    pub fn send(&mut self, p: Value) -> Value {
        let mut t = link();
        if p["session_id"].is_string() {
            let r = rpc(
                &mut t,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
            assert!(r.get("result").is_some(), "{r}");
        }
        rpc(&mut t, &mut self.mount(), METHOD, p)
    }
    pub fn ok(&mut self, p: Value) -> Value {
        let v = self.send(p);
        assert!(v.get("result").is_some(), "{v}");
        v["result"].clone()
    }
    pub fn error(&mut self, p: Value, code: i32, reason: &str) {
        let v = self.send(p);
        assert_eq!(v["error"]["code"], code, "{v}");
        assert_eq!(v["error"]["data"]["reason"], reason, "{v}");
        assert!(v.get("result").is_none());
    }
    pub fn denied(&mut self, p: Value) {
        self.error(p, 4001, "permission_denied");
    }
    pub fn unavailable(&mut self, p: Value) {
        self.error(p, 5031, "browser_unavailable");
    }
    pub fn allow(&mut self, urls: &[&str]) {
        self.backend
            .owned
            .extend(urls.iter().map(|s| s.to_string()));
    }
    pub fn discover(&mut self, url: &str) {
        self.backend
            .replies
            .push_back(Ok(Some(json!({"webSocketDebuggerUrl":url}))));
    }
    pub fn existing(&mut self) {
        self.browsers
            .endpoints
            .set(HOME, Some(WS), |_, _| true)
            .unwrap();
    }
    pub fn unchanged(&self) {
        assert_eq!(self.browsers.endpoints.generation(HOME), 1);
        assert_eq!(self.browsers.endpoints.live(HOME), Some(WS));
    }
    pub fn clean(&self) {
        assert!(
            self.backend.probes.is_empty()
                && self.backend.flushes.is_empty()
                && self.backend.events.is_empty()
                && self.backend.retired.is_empty()
        );
        assert_eq!(self.backend.launches, 0);
    }
}
