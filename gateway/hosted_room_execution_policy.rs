//! Execution policy snapshots. A matching digest is not an authorization grant.
use crate::session_rules::hosted_rooms::{bounded_int, compact_json, identifier};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub const POLICY_VERSION: u64 = 1;
pub const MAX_POLICY_TOOLSETS: usize = 128;
pub const MAX_POLICY_ITERATIONS: i64 = (1_i64 << 53) - 1;
const FIELDS: [&str; 6] = [
    "version",
    "target_profile",
    "enabled_toolsets",
    "approval_mode",
    "max_iterations",
    "policy_digest",
];
fn digest(unsigned: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(compact_json(unsigned, true).as_bytes())
    )
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomExecutionPolicy {
    pub target_profile: String,
    pub enabled_toolsets: Vec<String>,
    pub approval_mode: String,
    pub max_iterations: i64,
    pub policy_digest: String,
}
impl RoomExecutionPolicy {
    fn unsigned(&self) -> Value {
        json!({"version":POLICY_VERSION,"target_profile":self.target_profile,"enabled_toolsets":self.enabled_toolsets,
            "approval_mode":self.approval_mode,"max_iterations":self.max_iterations})
    }
    pub fn from_mapping(v: &Value) -> Result<Self, String> {
        if !v
            .as_object()
            .is_some_and(|m| m.len() == FIELDS.len() && FIELDS.iter().all(|k| m.contains_key(*k)))
        {
            return Err("execution policy fields are invalid".into());
        }
        if v["version"].as_u64() != Some(POLICY_VERSION) {
            return Err("execution policy version is unsupported".into());
        }
        let target_profile = identifier(&v["target_profile"], "target_profile", 128)?;
        let raw = v["enabled_toolsets"]
            .as_array()
            .filter(|a| (1..=MAX_POLICY_TOOLSETS).contains(&a.len()))
            .ok_or("enabled_toolsets are invalid")?;
        let mut enabled_toolsets = raw
            .iter()
            .map(|s| identifier(s, "enabled_toolset", 128))
            .collect::<Result<Vec<_>, _>>()?;
        enabled_toolsets.sort();
        enabled_toolsets.dedup();
        if enabled_toolsets.len() != raw.len() || !enabled_toolsets.iter().any(|s| s == "bot_room")
        {
            return Err("enabled_toolsets are invalid".into());
        }
        let approval_mode = v["approval_mode"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !matches!(approval_mode.as_str(), "manual" | "smart" | "off") {
            return Err("approval_mode is invalid".into());
        }
        let max_iterations = bounded_int(
            &v["max_iterations"],
            "max_iterations is invalid",
            1,
            Some(MAX_POLICY_ITERATIONS),
        )?;
        let policy_digest = v["policy_digest"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let policy = Self {
            target_profile,
            enabled_toolsets,
            approval_mode,
            max_iterations,
            policy_digest,
        };
        if policy.policy_digest != digest(&policy.unsigned()) {
            return Err("policy_digest does not match the execution policy".into());
        }
        Ok(policy)
    }
    pub fn as_mapping(&self) -> Value {
        let mut v = self.unsigned();
        v["policy_digest"] = json!(self.policy_digest);
        v
    }
}
pub fn execution_policy_mapping(
    profile: &str,
    config: &Value,
    platform_tools: &[String],
    default_turns: i64,
) -> Result<Value, String> {
    if !config.is_object() {
        return Err("gateway config is invalid".into());
    }
    let profile = identifier(&json!(profile), "target_profile", 128)?;
    let mut names = platform_tools
        .iter()
        .map(|s| identifier(&json!(s), "enabled_toolset", 128))
        .collect::<Result<Vec<_>, _>>()?;
    names.push("bot_room".into());
    names.sort();
    names.dedup();
    let mode = if config["approvals"]["mode"]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("smart"))
    {
        "smart"
    } else {
        "manual"
    };
    let raw = &config["agent"]["max_turns"];
    let turns = if raw.is_null() {
        default_turns
    } else {
        raw.as_i64()
            .or_else(|| raw.as_str()?.trim().parse().ok())
            .ok_or("invalid max_turns")?
    };
    let mut value = json!({"version":POLICY_VERSION,"target_profile":profile,"enabled_toolsets":names,"approval_mode":mode,"max_iterations":turns.min(MAX_POLICY_ITERATIONS)});
    value["policy_digest"] = json!(digest(&value));
    Ok(RoomExecutionPolicy::from_mapping(&value)?.as_mapping())
}
/// Borrowed per-request scope. Dropping the scope leaves the prior binding unchanged.
pub struct PolicyScope<'a> {
    policy: &'a RoomExecutionPolicy,
    profile_routed: bool,
}
impl<'a> PolicyScope<'a> {
    pub fn bind(
        policy: &'a RoomExecutionPolicy,
        current: &RoomExecutionPolicy,
        profile_routed: bool,
    ) -> Result<Self, String> {
        if policy != current
            || policy.approval_mode == "off"
            || digest(&policy.unsigned()) != policy.policy_digest
        {
            return Err("room policy unavailable or stale".into());
        }
        Ok(Self {
            policy,
            profile_routed,
        })
    }
    pub fn current_room_execution_policy(&self) -> &RoomExecutionPolicy {
        self.policy
    }
    pub fn profile_routed(&self) -> bool {
        self.profile_routed
    }
}

crate::hermes_cli::config::readers! {
    Config {
        agent,
        approvals,
    }
}

crate::native::failure::named! {
    RoomExecutionPolicyError: ["ValueError", "Exception"],
}
