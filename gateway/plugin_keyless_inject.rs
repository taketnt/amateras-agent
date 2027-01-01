//! Select a local plugin target without guessing across profiles or CLI viewers.
use super::{
    authz_mixin::Authorization,
    bot_loop_guard::BotLoopGuard,
    run_adapters::AdapterLifecycle,
    run_plugin_injection::{AutomationSink, Injection},
    session_authorities::SessionAuthorities,
    session_contract::{AdmissionReceipt, AuthorityRefusal, SessionResult},
    session_envelope::NativeHost,
    session_ingress::NativeLane,
    session_local::LocalSessionAdapter,
};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
pub struct Live {
    pub route: String,
    pub session_id: String,
    pub source: Arc<Value>,
    pub subscribers: usize,
    pub policy_source: String,
}
pub struct LocalProfile {
    pub adapter: LocalSessionAdapter,
    pub sessions: Vec<Live>,
    pub retiring: bool,
}
fn denied() -> AuthorityRefusal {
    AuthorityRefusal::new("permission_denied")
}
pub fn resolve<'a>(
    owners: &'a SessionAuthorities<LocalProfile>,
    home: &Path,
    calling_key: &str,
) -> SessionResult<&'a Live> {
    let profile = owners.require(home)?;
    if profile.retiring {
        return Err(denied());
    }
    let sources: Vec<_> = profile.sessions.iter().map(|s| s.source.clone()).collect();
    let mut candidates = profile.sessions.iter().filter(|s| {
        if s.route.is_empty() || s.session_id.is_empty() || s.source["platform"] != "local" {
            return false;
        }
        let Some(chat) = s.source["chat_id"].as_str() else {
            return false;
        };
        profile.adapter.authorize_source(chat, &s.source, &sources)
            && if calling_key.is_empty() {
                s.subscribers > 0 && s.policy_source == "cli"
            } else {
                s.route == calling_key
            }
    });
    let first = candidates.next().ok_or_else(denied)?;
    if candidates.next().is_some() {
        return Err(denied());
    }
    Ok(first)
}
pub struct Keyless<'a> {
    pub home: &'a Path,
    pub calling_key: &'a str,
    pub plugin_id: &'a str,
    pub content: &'a str,
    pub nonce: &'a str,
}
impl Keyless<'_> {
    pub fn admit<R: AdmissionRepository, H: NativeHost>(
        &self,
        (owners, adapters): (&SessionAuthorities<LocalProfile>, &AdapterLifecycle),
        lane: &NativeLane<'_, R, H>,
        checks: (&Authorization<'_>, &BotLoopGuard, f64),
        accepting: impl Fn() -> bool,
        lookup: impl FnOnce(&str) -> Option<String>,
        sink: &mut impl AutomationSink,
    ) -> SessionResult<AdmissionReceipt> {
        if !accepting() {
            return Err(denied());
        }
        let session = resolve(owners, self.home, self.calling_key)?;
        let id = lookup(&session.route).ok_or_else(denied)?;
        if !accepting()
            || id != session.session_id
            || id != lane.target.session_id
            || !owners.active(Some(self.home)).is_some_and(|a| {
                owners
                    .for_home(self.home)
                    .is_some_and(|b| std::ptr::eq(a, b))
            })
        {
            return Err(denied());
        }
        Injection {
            home: self.home,
            plugin_id: self.plugin_id,
            session_key: &session.route,
            content: self.content,
            nonce: self.nonce,
        }
        .admit(lane, owners, |p| p.retiring, adapters, checks, sink)
    }
}
#[derive(Default)]
pub struct WarningWindow(BTreeMap<(String, String), Instant>);
impl WarningWindow {
    pub fn should_warn(&mut self, plugin: &str, kind: &str, now: Instant) -> bool {
        self.0
            .retain(|_, t| now.saturating_duration_since(*t) < Duration::from_secs(300));
        let key = (plugin.to_owned(), kind.to_owned());
        if self.0.contains_key(&key) {
            return false;
        }
        self.0.insert(key, now);
        true
    }
}

pub const WARN_WINDOW_S: f64 = 300.0;
