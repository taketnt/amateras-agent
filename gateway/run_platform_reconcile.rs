//! Compare trusted configuration snapshots, plan lifecycle actions, and accumulate receipts.
use super::{
    platform_env::PublicEnv,
    platform_registry::{bundled_metadata, SUPPORTED},
    run_adapters::AdapterLifecycle,
    run_adapters_recovery::AdapterKey,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, PartialEq, Eq)]
pub struct BuildPrint {
    pub config: String,
    pub env: Option<String>,
    pub ready: Option<bool>,
    pub plugin: String,
}
impl BuildPrint {
    pub fn differs(&self, other: &Self) -> bool {
        self.config != other.config
            || matches!((&self.env,&other.env),(Some(a),Some(b)) if a!=b)
            || (self.ready == Some(false) && other.ready == Some(true))
    }
    pub fn built(mut self) -> Self {
        self.ready = None;
        self
    }
}
fn digest(data: &Value) -> String {
    format!("{:x}", Sha256::digest(data.to_string().as_bytes()))[..16].to_string()
}
/// Environment values must be public settings or opaque credential revisions.
pub fn platform_build_print(
    platform: &str,
    settings: &Value,
    env: Option<&PublicEnv>,
    owner: &str,
    revision: &str,
    ready: Option<bool>,
) -> Result<BuildPrint, &'static str> {
    if platform == "api_server" || !SUPPORTED.contains(&platform) {
        return Err("unsupported adapter");
    }
    let mut settings = settings
        .as_object()
        .ok_or("invalid adapter config")?
        .clone();
    settings.remove("home_channel");
    if let Some(extra) = settings.get_mut("extra") {
        let extra = extra.as_object_mut().ok_or("invalid adapter settings")?;
        extra.remove("group_sessions_per_user");
        extra.remove("thread_sessions_per_user");
    }
    let meta = bundled_metadata(platform).ok_or("unknown adapter")?;
    let skip: Vec<_> = [
        "allowed_users_env",
        "allow_all_env",
        "group_allowed_chats_env",
        "allow_bots_env",
        "cron_deliver_env_var",
    ]
    .into_iter()
    .filter_map(|key| meta[key].as_str())
    .filter(|s| !s.is_empty())
    .collect();
    let prefix = format!("{}_", platform.to_ascii_uppercase());
    let env = env.map(|map| {
        let owned: BTreeMap<_, _> = map
            .iter()
            .filter(|(k, _)| {
                let key = k.as_str();
                let declared = meta["required_env"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|n| n.as_str() == Some(key)));
                (key.starts_with(&prefix) || declared)
                    && !key.starts_with("AMATERAS_")
                    && !key.starts_with("GATEWAY_")
                    && !skip
                        .iter()
                        .any(|s| key == *s || key.starts_with(&format!("{s}_")))
            })
            .collect();
        digest(&json!(owned))
    });
    Ok(BuildPrint {
        config: digest(&json!([settings, true, owner, revision])),
        env,
        ready,
        plugin: if revision.is_empty() {
            String::new()
        } else {
            digest(&json!([owner, revision]))
        },
    })
}
pub type Prints = BTreeMap<String, BuildPrint>;
#[derive(Default)]
pub struct PlatformPlan {
    pub start: Vec<String>,
    pub restart: Vec<String>,
    pub stop: Vec<String>,
    pub forget: Vec<String>,
}
impl PlatformPlan {
    pub fn changed(&self) -> bool {
        !(self.start.is_empty() && self.restart.is_empty() && self.stop.is_empty())
    }
}
pub fn plan_platform_changes(
    wanted: &Prints,
    built: &Prints,
    live: &BTreeSet<String>,
) -> PlatformPlan {
    let mut p = PlatformPlan::default();
    for (name, new) in wanted {
        match built.get(name) {
            None => p.start.push(name.clone()),
            Some(old) if old.differs(new) => {
                if live.contains(name) {
                    p.restart.push(name.clone())
                } else {
                    p.start.push(name.clone())
                }
            }
            _ => {}
        }
    }
    for name in built.keys().filter(|k| !wanted.contains_key(*k)) {
        if live.contains(name) {
            p.stop.push(name.clone())
        } else {
            p.forget.push(name.clone())
        }
    }
    p
}
/// An unreadable snapshot is never interpreted as an empty configuration.
pub fn reconcile_plan(
    profile: &str,
    wanted: Result<&Prints, &'static str>,
    built: &Prints,
    adapters: &AdapterLifecycle,
    active_platforms: &BTreeSet<String>,
) -> Result<(PlatformPlan, Vec<String>), &'static str> {
    let wanted = wanted?;
    let mut live = BTreeSet::new();
    for name in wanted.keys().chain(built.keys()) {
        let key = AdapterKey::new(profile, name)?;
        if adapters.is_live(&key) {
            live.insert(name.clone());
        }
    }
    let mut plan = plan_platform_changes(wanted, built, &live);
    let mut deferred = vec![];
    for actions in [&mut plan.restart, &mut plan.stop] {
        actions.retain(|name| {
            if active_platforms.contains(name) {
                deferred.push(name.clone());
                false
            } else {
                true
            }
        });
    }
    Ok((plan, deferred))
}
const CHANGES: [&str; 4] = ["started", "restarted", "stopped", "installed"];
#[derive(Default)]
pub struct PlatformChangeLedger {
    latest: BTreeMap<String, Value>,
}
impl PlatformChangeLedger {
    pub fn record(&mut self, mut receipt: Value) -> Result<(), &'static str> {
        let profile = receipt["profile"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("invalid receipt")?
            .to_owned();
        let previous = self.latest.get(&profile).unwrap_or(&Value::Null);
        for key in CHANGES {
            let mut names: Vec<String> = Vec::new();
            for list in [&previous[key], &receipt[key]] {
                if list.is_null() {
                    continue;
                }
                for name in list.as_array().ok_or("invalid receipt list")? {
                    let name = name.as_str().ok_or("invalid receipt platform")?;
                    AdapterKey::new(&profile, name)?;
                    if !names.iter().any(|s| s == name) {
                        names.push(name.into());
                    }
                }
            }
            receipt[key] = json!(names);
        }
        self.latest.insert(profile, receipt);
        Ok(())
    }
    pub fn drain(&mut self, profile: &str) -> Option<Value> {
        let latest = self.latest.get_mut(profile)?;
        let mut out = latest.clone();
        for key in CHANGES {
            latest[key] = json!([]);
        }
        let changed = CHANGES[..3]
            .iter()
            .any(|key| out[*key].as_array().is_some_and(|a| !a.is_empty()));
        out["changed"] = json!(changed);
        Some(out)
    }
    pub fn forget(&mut self, profile: &str) {
        self.latest.remove(profile);
    }
}

crate::hermes_cli::config::readers! {
    Settings {
        extra,
    }
}

crate::native::records::record! {
    BuildPrint {
        config,
        env => null,
        ready => null,
        plugin => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PlatformPlan {
        start,
        restart,
        stop,
        forget => [],
    }
}

crate::native::records::record! {
    pub struct BootPlatformBaseline {
        home: std::path::PathBuf,
        credential_print: String,
        dotenv: serde_json::Map<String, serde_json::Value>,
        signature: Vec<serde_json::Value>,
    }
}

crate::native::failure::named! {
    PlatformConfigUnreadable: ["Exception"],
}

crate::native::inputs::fields! {
    Params {
        home,
    }
}

pub const TURN_POLL_SECS: f64 = 0.5;
pub const VERB_WAIT_SECS: f64 = 10.0;
pub const RECOVERY_HEAD_START_SECS: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        profile,
    }
    Settings {
        extra || {},
    }
    Slot {
        paused,
    }
}

crate::native::inputs::required! {
    Lists {
        restarted,
        started,
        stopped,
    }
    Slot {
        config,
        hot_start,
    }
}

crate::native::inputs::edits! {
    Slot {
        pop_deferred_install remove ["deferred_install"] => null,
    }
}

crate::native::inputs::assign! {
    Settings {
        set_extra ["extra"],
    }
    Slot {
        set_deferred_install ["deferred_install"] => true,
        set_hot_start ["hot_start"],
        set_next_retry ["next_retry"],
    }
}

crate::native::inputs::checks! {
    Slot {
        has_paused ["paused"] truthy,
    }
}
