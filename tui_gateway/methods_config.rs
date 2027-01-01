//! Host-selected local profile preferences. The authenticated host chooses
//! the directory, write policy, installed skin names and managed keys.
use super::{
    contracts::config_free_tier_control::Preference,
    method_ctx::{Handler, Outgoing},
    methods_config_set::prepare,
    server_requests::Answer,
};
use crate::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult},
        session_tui_config::preference,
    },
    hermes_cli::{
        config_backend::{parse, read_versioned},
        config_store::{ConfigPatch, ConfigStore},
    },
};
use serde_json::Value;
use std::path::Path;

pub struct ProfilePreferences<'a> {
    subject: &'a str,
    profile: &'a str,
    home: &'a Path,
    policy: Option<WritePolicy<'a>>,
    managed: ConfigPatch,
}

pub struct WritePolicy<'a> {
    pub locked: &'a [&'a str],
    pub skins: &'a [String],
}

fn unavailable<T>(result: Result<T, String>) -> ControlResult<T> {
    result.map_err(|_| AuthorityRefusal::new("storage_unavailable"))
}

impl<'a> ProfilePreferences<'a> {
    pub fn new(subject: &'a str, profile: &'a str, home: &'a Path) -> ControlResult<Self> {
        if subject.trim().is_empty()
            || profile.trim().is_empty()
            || !home.is_absolute()
            || home.is_symlink()
        {
            return Err(denied());
        }
        Ok(Self {
            subject,
            profile,
            home,
            policy: None,
            managed: ConfigPatch::default(),
        })
    }
    /// Managed values override the file and are locked automatically.
    pub fn managed(mut self, values: ConfigPatch) -> Self {
        self.managed = values;
        self
    }
    pub fn writable(mut self, policy: WritePolicy<'a>) -> Self {
        self.policy = Some(policy);
        self
    }
    pub fn mount<H: Handler>(self, host: &'a mut H) -> WithPreferences<'a, H> {
        WithPreferences {
            host,
            settings: self,
        }
    }
    fn access(&self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        actor.authorize("session:read", p)?;
        if self.subject != actor.subject()
            || self.profile != actor.profile()
            || self.home.is_symlink()
        {
            return Err(denied());
        }
        let policy = match method {
            "config.set" => {
                actor.authorize("session:control", p)?;
                fields(p, &["profile", "session_id", "key", "value"])?;
                Some(self.policy.as_ref().ok_or_else(denied)?)
            }
            "config.get" => {
                fields(p, &["profile", "session_id", "key"])?;
                None
            }
            _ => return Err(invalid()),
        };
        if p.get("session_id").is_some() {
            actor.session(
                p,
                if policy.is_some() {
                    "session:control"
                } else {
                    "session:read"
                },
            )?;
        }
        let key = Preference::lookup(text(&p["key"])?).ok_or_else(invalid)?;
        let (source, version) = unavailable(read_versioned(self.home))?;
        let raw = unavailable(parse(&source))?;
        let effective = unavailable(self.managed.apply(&raw, &[]))?;
        let Some(policy) = policy else {
            return Ok(preference(&effective, key));
        };
        let (patch, result) = prepare(&effective, key, &p["value"], policy.skins)?;
        if patch.set.is_empty() && patch.unset.is_empty() {
            return Ok(result);
        }
        let mut locks = policy.locked.to_vec();
        locks.extend(
            self.managed
                .set
                .keys()
                .chain(&self.managed.unset)
                .map(String::as_str),
        );
        // Preflight the exact paths for a managed refusal. patch_keys repeats
        // the check under lock against the same file version.
        let preview = patch.apply(&raw, &locks).map_err(|_| denied())?;
        // A literal dotted key can shadow a nested path in a legacy file.
        // Do not acknowledge a change that would be invisible on the next read.
        let next = unavailable(self.managed.apply(&preview, &[]))?;
        if preference(&next, key)["value"] != result["value"] {
            return Err(invalid());
        }
        unavailable(ConfigStore::for_home(self.home).patch_keys(&patch, version, &locks))?;
        Ok(result)
    }
}

pub struct WithPreferences<'a, H> {
    host: &'a mut H,
    settings: ProfilePreferences<'a>,
}
impl<H: Handler> Handler for WithPreferences<'_, H> {
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(a, sid)
    }
    fn owner(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.host.owner(a, sid)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.host.accepts(a, m)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if p.get("session_id").is_some() {
            return Err(invalid());
        }
        self.settings.access(a, m, p)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if matches!(m, "config.get" | "config.set")
            && p["key"].as_str().and_then(Preference::lookup).is_some()
        {
            self.host.owner(a, text(&p["session_id"])?)?;
            return self.settings.access(a, m, p);
        }
        self.host.call(a, m, p)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
}
