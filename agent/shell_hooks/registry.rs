use super::{
    consent::{approval_key, Consent},
    spec::{parse_hooks, ShellHookSpec},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
#[derive(Clone, Copy, Default)]
pub struct Features {
    pub enabled: bool,
    pub safe_mode: bool,
    pub safe_worker: bool,
}
impl Features {
    pub fn allowed(self) -> bool {
        self.enabled && !self.safe_mode && !self.safe_worker
    }
}
#[derive(Clone)]
pub struct Registration {
    pub(super) spec: ShellHookSpec,
    pub(super) digest: String,
    pub(super) profile: String,
    pub(super) revoked: Arc<AtomicBool>,
}
impl Registration {
    pub fn spec(&self) -> &ShellHookSpec {
        &self.spec
    }
    pub fn key(&self) -> String {
        approval_key(&self.profile, &self.spec)
    }
    pub fn cancelled(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }
    fn cancel(&self) {
        self.revoked.store(true, Ordering::Release);
    }
}
#[derive(Default)]
pub struct Registry {
    active: BTreeMap<String, Registration>,
}
impl Registry {
    pub fn for_event<'a>(
        &'a self,
        profile: &'a str,
        event: &'a str,
    ) -> impl Iterator<Item = &'a Registration> {
        self.active
            .values()
            .filter(move |r| r.profile == profile && r.spec.event == event && !r.cancelled())
    }
    pub fn clear_profile(&mut self, profile: &str) {
        self.active.retain(|_, r| {
            if r.profile == profile {
                r.cancel();
                false
            } else {
                true
            }
        });
    }
    pub fn revoke(&mut self, consent: &mut Consent, command: &str) -> usize {
        self.active.retain(|_, r| {
            if r.profile == consent.profile() && r.spec.command == command {
                r.cancel();
                false
            } else {
                true
            }
        });
        consent.revoke(command)
    }
    pub fn sync_from_config(
        &mut self,
        profile: &str,
        cfg: &Value,
        grants: Option<&Consent>,
        features: Features,
    ) -> Result<usize, &'static str> {
        if !features.allowed() {
            self.clear_profile(profile);
            return Ok(0);
        }
        let Some(consent) = grants.filter(|v| v.profile() == profile) else {
            self.clear_profile(profile);
            return Err("unreadable hook consent");
        };
        let parsed = parse_hooks(&cfg["hooks"]);
        if !cfg.is_object() || !parsed.complete {
            self.clear_profile(profile);
            return Err("invalid hook configuration");
        }
        let mut wanted = BTreeMap::new();
        for spec in parsed.specs {
            let Some(pin) = consent.pinned(&spec) else {
                continue;
            };
            let key = approval_key(profile, &spec);
            let reg = self
                .active
                .get(&key)
                .filter(|r| !r.cancelled() && r.digest == pin)
                .cloned()
                .unwrap_or_else(|| Registration {
                    spec,
                    profile: profile.into(),
                    digest: pin.into(),
                    revoked: Arc::new(AtomicBool::new(false)),
                });
            wanted.insert(key, reg);
        }
        self.active.retain(|k, r| {
            if r.profile != profile {
                return true;
            }
            if !wanted
                .get(k)
                .is_some_and(|v| Arc::ptr_eq(&v.revoked, &r.revoked))
            {
                r.cancel();
            }
            false
        });
        let n = wanted.len();
        self.active.extend(wanted);
        Ok(n)
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        for r in self.active.values() {
            r.cancel();
        }
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        hooks,
    }
}

crate::native::inputs::required! {
    Allowlist {
        approvals,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        hooks,
    }
}
