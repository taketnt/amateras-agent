//! Known capability IDs, consent disclosure and profile-scoped grants.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const GRANTED_KEY: &str = "granted_capabilities";
pub const CONSENT_KEY: &str = "capabilities_consent";
pub const CAPABILITY_REGISTRY: &[(&str, &[&str], &str)] = &[
    (
        "tools.override",
        &["allow_tool_override"],
        "Replace built-in tools and see their inputs.",
    ),
    (
        "llm.provider_override",
        &["llm", "allow_provider_override"],
        "Select a different provider for authorized host calls.",
    ),
    (
        "llm.model_override",
        &["llm", "allow_model_override"],
        "Select another model for host calls.",
    ),
    (
        "llm.agent_id_override",
        &["llm", "allow_agent_id_override"],
        "Use a different agent identity.",
    ),
    (
        "llm.profile_override",
        &["llm", "allow_profile_override"],
        "Select a different authorization profile.",
    ),
    (
        "llm.task_override",
        &["llm", "allow_task_override"],
        "Select a host auxiliary task.",
    ),
    (
        "llm.side_question",
        &[],
        "Ask a follow-up using the full session and memory. Requires a separate request.",
    ),
    (
        "llm.session_fork",
        &[],
        "Prepare a session copy with memory and permitted tools. Requires a separate request.",
    ),
    (
        "skills.catalog",
        &[],
        "Offer a skill catalog and manage approved changes to local skills.",
    ),
    (
        "conversation.cards",
        &[],
        "Post display-only cards to conversations.",
    ),
    (
        "gateway.platform_actions",
        &["allow_platform_actions"],
        "Act as the gateway bot on connected platforms.",
    ),
];

fn spec(id: &str) -> Option<(&'static [&'static str], &'static str)> {
    CAPABILITY_REGISTRY
        .iter()
        .find(|row| row.0 == id)
        .map(|row| (row.1, row.2))
}

pub fn parse_declared_capabilities(raw: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    raw.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| spec(id).is_some() && seen.insert(*id))
        .map(str::to_owned)
        .collect()
}

pub fn capability_set_hash(ids: &[String]) -> String {
    let unique: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    let text = unique.into_iter().collect::<Vec<_>>().join("\n");
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub fn capability_disclosure(manifest: &Value) -> Value {
    let declared = parse_declared_capabilities(&manifest["capabilities"]);
    let mut descriptions = json!({});
    for id in &declared {
        if let Some((_, description)) = spec(id) {
            descriptions[id.as_str()] = json!(description);
        }
    }
    json!({"declared":declared,"hash":capability_set_hash(&declared),"descriptions":descriptions})
}

pub fn validate_install_consent(
    manifest: &Value,
    sha: &str,
    consent: &Value,
) -> Result<(), &'static str> {
    if sha.trim().is_empty()
        || consent["sha"] != sha
        || consent["hash"] != capability_disclosure(manifest)["hash"]
    {
        return Err("The source or capability review changed. Re-open the install dialog to review it again.");
    }
    Ok(())
}

pub fn granted_capabilities(plugin: &str, config: &Value) -> BTreeSet<String> {
    parse_declared_capabilities(&config["plugins"]["entries"][plugin][GRANTED_KEY])
        .into_iter()
        .collect()
}

pub fn plugin_capability_granted(plugin: &str, capability: &str, config: &Value) -> bool {
    let Some((legacy, _)) = spec(capability) else {
        return false;
    };
    if plugin.trim().is_empty() {
        return false;
    }
    let entry = &config["plugins"]["entries"][plugin];
    granted_capabilities(plugin, config).contains(capability)
        || (!legacy.is_empty()
            && legacy.iter().fold(entry, |v, key| &v[*key]) == &Value::Bool(true))
}

pub fn pending_capabilities(plugin: &str, declared: &[String], config: &Value) -> Vec<String> {
    let granted = granted_capabilities(plugin, config);
    parse_declared_capabilities(&json!(declared))
        .into_iter()
        .filter(|c| !granted.contains(c))
        .collect()
}

pub fn consent_hash<'a>(plugin: &str, config: &'a Value) -> Option<&'a str> {
    config["plugins"]["entries"][plugin][CONSENT_KEY]["hash"]
        .as_str()
        .filter(|s| !s.is_empty())
}

pub fn declared_set_changed(plugin: &str, declared: &[String], config: &Value) -> bool {
    let hash = capability_set_hash(&parse_declared_capabilities(&json!(declared)));
    consent_hash(plugin, config) != Some(hash.as_str())
}

pub(super) fn child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Value {
    if !parent.is_object() {
        *parent = json!({});
    }
    if !parent[key].is_object() {
        parent[key] = json!({});
    }
    &mut parent[key]
}

/// Commit only after the profile-local writer has accepted the complete change.
pub fn record_consent(
    config: &mut Value,
    plugin: &str,
    grants: &[String],
    declared: &[String],
    utc: &str,
    persist: impl FnOnce(&Value) -> Result<(), String>,
) -> Result<(), String> {
    let known = parse_declared_capabilities(&json!(declared));
    if plugin.trim().is_empty()
        || utc.trim().is_empty()
        || grants.iter().any(|cap| !known.contains(cap))
    {
        return Err("invalid consent".into());
    }
    let mut next = config.clone();
    let mut merged = granted_capabilities(plugin, &next);
    merged.extend(grants.iter().cloned());
    let entry = child(child(child(&mut next, "plugins"), "entries"), plugin);
    entry[GRANTED_KEY] = json!(merged);
    entry[CONSENT_KEY] = json!({"hash":capability_set_hash(&known),"granted_at":utc});
    for cap in merged {
        if let Some((path, _)) = spec(&cap) {
            if let Some((leaf, parents)) = path.split_last() {
                let mut node = &mut *entry;
                for part in parents {
                    node = child(node, part);
                }
                node[*leaf] = json!(true);
            }
        }
    }
    persist(&next)?;
    *config = next;
    Ok(())
}

crate::hermes_cli::config::readers! {
    Cfg {
        plugins_entries ["plugins", "entries"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct CapabilitySpec {
        id: String,
        legacy_path: Vec<String>,
        description: String,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        plugins || {},
    }
    Manifest {
        capabilities,
    }
}

crate::native::inputs::required! {
    Disclosure {
        hash,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Consent {
        sha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_invalid_grants_are_denied() {
        let cfg = json!({"plugins":{"entries":{"p":{"allow_tool_override":"false","granted_capabilities":["unknown"]}}}});
        assert!(!plugin_capability_granted("p", "unknown", &cfg));
        assert!(!plugin_capability_granted("p", "tools.override", &cfg));
        assert_eq!(
            parse_declared_capabilities(&json!([" tools.override ", "tools.override", 5])),
            ["tools.override"]
        );
    }

    #[test]
    fn consent_is_bound_to_commit_and_declaration() {
        let mut manifest = json!({"capabilities":["conversation.cards"]});
        let consent = json!({"sha":"v1","hash":capability_disclosure(&manifest)["hash"]});
        assert!(validate_install_consent(&manifest, "v1", &consent).is_ok());
        assert!(validate_install_consent(&manifest, "v2", &consent).is_err());
        manifest["capabilities"] = json!(["llm.side_question"]);
        assert!(validate_install_consent(&manifest, "v1", &consent).is_err());
    }
}
