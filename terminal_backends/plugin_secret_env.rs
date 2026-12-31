//! Inspect parsed manifests supplied by the host without loading plugin code.
use super::local_secret_handoff::valid_env_name;
use serde_json::Value;
use std::collections::BTreeSet;
pub fn manifest_secret_names(manifests: &[Value]) -> Result<BTreeSet<String>, &'static str> {
    let mut keys = BTreeSet::new();
    for manifest in manifests {
        if !manifest.is_object() {
            return Err("invalid plugin manifest");
        }
        for schema in ["config_schema", "editor_schema", "environment"] {
            let Some(fields) = manifest.get(schema) else {
                continue;
            };
            for (name, spec) in fields.as_object().ok_or("invalid plugin fields")? {
                if spec["type"] == "secret" || spec["secret"] == true || spec["sensitive"] == true {
                    let env = spec["env"].as_str().unwrap_or(name);
                    if !valid_env_name(env) {
                        return Err("invalid secret name");
                    }
                    keys.insert(env.to_ascii_uppercase());
                }
            }
        }
    }
    Ok(keys)
}

pub const ORDERED_MANIFEST_FILES: &[&str] = &["plugin.yaml", "plugin.yml", "plugin.json"];
