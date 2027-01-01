//! Approval snapshots are stored by a trusted profile owner. Never load grants from hook configuration.
use super::spec::ShellHookSpec;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
pub const ALLOWLIST_FILENAME: &str = "shell-hooks-allowlist.json";
pub fn allowlist_path(home: &Path) -> PathBuf {
    home.join(ALLOWLIST_FILENAME)
}
pub fn script_content_hash(contents: &[u8]) -> String {
    format!("{:x}", Sha256::digest(contents))
}
pub fn approval_key(profile: &str, s: &ShellHookSpec) -> String {
    script_content_hash(
        json!([
            "amateras.hook.v1",
            profile,
            s.event,
            s.command,
            s.matcher,
            s.timeout,
            s.fail_closed,
            s.async_rewake,
            s.max_consecutive_wakes
        ])
        .to_string()
        .as_bytes(),
    )
}
fn hash_valid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
#[derive(Clone)]
pub struct Consent {
    profile: String,
    entries: BTreeMap<String, Value>,
}
impl Consent {
    pub fn empty(profile: &str) -> Result<Self, &'static str> {
        if profile.trim().is_empty() || profile.trim() != profile {
            return Err("invalid hook profile");
        }
        Ok(Self {
            profile: profile.into(),
            entries: BTreeMap::new(),
        })
    }
    /// Read only from the profile's protected allowlist. Legacy unpinned commands must be approved again.
    pub fn load_allowlist(profile: &str, data: &Value) -> Result<Self, &'static str> {
        let mut c = Self::empty(profile)?;
        if data["profile"] != profile {
            return Err("wrong approval profile");
        }
        for entry in data["approvals"].as_array().ok_or("invalid approvals")? {
            let key = entry["scope"]
                .as_str()
                .filter(|s| hash_valid(s))
                .ok_or("missing approval scope")?;
            if !entry["script_hash_at_approval"]
                .as_str()
                .is_some_and(hash_valid)
                || !entry["event"].is_string()
                || !entry["command"].is_string()
            {
                return Err("invalid approval");
            }
            if c.entries.insert(key.into(), entry.clone()).is_some() {
                return Err("duplicate approval");
            }
        }
        Ok(c)
    }
    /// The host owns exclusive locking, restrictive permissions and atomic replacement.
    pub fn save_allowlist(&self) -> Value {
        json!({"profile":self.profile,"approvals":self.entries.values().collect::<Vec<_>>()})
    }
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn record_approval(
        &mut self,
        s: &ShellHookSpec,
        script: &[u8],
        at: &str,
        confirm: impl FnOnce(&str, &ShellHookSpec, &str) -> bool,
    ) -> Result<(), &'static str> {
        if !s.valid() || script.is_empty() || at.trim().is_empty() {
            return Err("invalid hook approval");
        }
        let hash = script_content_hash(script);
        if !confirm(&self.profile, s, &hash) {
            return Err("human consent required");
        }
        let scope = approval_key(&self.profile, s);
        self.entries.insert(scope.clone(),json!({"scope":scope,"event":s.event,"command":s.command,"approved_at":at,"script_hash_at_approval":hash}));
        Ok(())
    }
    pub fn revoke(&mut self, command: &str) -> usize {
        let count = self.entries.len();
        self.entries.retain(|_, v| v["command"] != command);
        count - self.entries.len()
    }
    pub fn pinned(&self, s: &ShellHookSpec) -> Option<&str> {
        let entry = self.entries.get(&approval_key(&self.profile, s))?;
        if entry["event"] != s.event || entry["command"] != s.command {
            return None;
        }
        entry["script_hash_at_approval"].as_str()
    }
    pub fn verify(&self, s: &ShellHookSpec, contents: &[u8]) -> Result<(), &'static str> {
        if contents.is_empty() {
            return Err("hook missing or unreadable");
        }
        if self.pinned(s).ok_or("hook consent missing")? != script_content_hash(contents) {
            return Err("hook changed since approval");
        }
        Ok(())
    }
}
crate::hermes_cli::config::readers! {
    Cfg {
        hooks_auto_accept => false,
    }
}

pub fn matches_launchers(value: &str) -> bool {
    matches!(
        value,
        "env" | "nohup" | "nice" | "timeout" | "time" | "sudo" | "uv"
    )
}

pub fn matches_truthy(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on")
}

pub fn matches_shells(value: &str) -> bool {
    matches!(value, "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish")
}

pub fn matches_interpreters(value: &str) -> bool {
    matches!(
        value,
        "python"
            | "pythonw"
            | "py"
            | "pypy"
            | "node"
            | "deno"
            | "bun"
            | "tsx"
            | "ts-node"
            | "ruby"
            | "perl"
            | "lua"
            | "php"
            | "rscript"
            | "osascript"
            | "pwsh"
            | "powershell"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        approvals => [],
    }
    Entry {
        script_hash_at_approval,
        script_mtime_at_approval,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        approvals,
    }
}

crate::native::inputs::required! {
    Data {
        approvals,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        script_hash_at_approval ["script_hash_at_approval"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        hooks_auto_accept => false,
    }
}

crate::native::inputs::assign! {
    Data {
        set_approvals ["approvals"],
    }
    Raw {
        set_approvals ["approvals"] => [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_or_scope_changes_invalidate() {
        let mut s = crate::agent::shell_hooks::spec::iter_configured_hooks(
            &json!({"hooks":{"pre_tool_call":[{"command":"/hook"}]}}),
        )
        .remove(0);
        let mut c = Consent::empty("local").unwrap();
        c.record_approval(&s, b"original", "time", |_, _, _| true)
            .unwrap();
        assert!(c.verify(&s, b"changed").is_err());
        assert!(Consent::load_allowlist("other", &c.save_allowlist()).is_err());
        s.timeout += 1;
        assert!(c.verify(&s, b"original").is_err());
        assert_eq!(c.revoke("/hook"), 1);
    }
}
