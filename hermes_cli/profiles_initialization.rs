use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn is_profile_staging(parts: &[&str]) -> bool {
    matches!(parts, ["profiles", name, ..] if name.starts_with('.') && name.contains(".staging-"))
}

fn copy_path(dst: &mut Value, src: &Value, path: &[&str]) {
    let (key, parents) = path.split_last().unwrap();
    let value = parents
        .iter()
        .try_fold(src, |v, &k| v.get(k))
        .and_then(|v| v.get(*key));
    let mut cursor = dst;
    for &k in parents {
        if !cursor[k].is_object() {
            if value.is_none() {
                return;
            }
            cursor[k] = json!({});
        }
        cursor = &mut cursor[k];
    }
    match value {
        Some(v) => cursor[*key] = v.clone(),
        None => {
            cursor.as_object_mut().unwrap().remove(*key);
        }
    }
}

/// Replace only consent settings, preserving the local recipient's approvals.
/// Decode YAML aliases into an owned value before passing the document here.
pub fn reset_shared_consent(cfg: &mut Value, recipient: Option<&Value>) -> Result<(), String> {
    let empty = json!({});
    let local = recipient.unwrap_or(&empty);
    if !cfg.is_object() || !local.is_object() {
        return Err("expected profile mappings".into());
    }
    cfg.as_object_mut().unwrap().remove("HERMES_ACCEPT_HOOKS");
    let mut ids = BTreeSet::new();
    for doc in [&*cfg, local] {
        if let Some(entries) = doc["plugins"]["entries"].as_object() {
            ids.extend(entries.keys().cloned());
        }
    }
    for key in [
        "hooks_auto_accept",
        "AMATERAS_ACCEPT_HOOKS",
        "command_allowlist",
    ] {
        copy_path(cfg, local, &[key]);
    }
    for id in ids {
        for key in [
            "granted_capabilities",
            "capabilities_consent",
            "allow_tool_override",
            "allow_platform_actions",
        ] {
            copy_path(cfg, local, &["plugins", "entries", &id, key]);
        }
        for key in [
            "allow_provider_override",
            "allow_model_override",
            "allow_agent_id_override",
            "allow_profile_override",
            "allow_task_override",
        ] {
            copy_path(cfg, local, &["plugins", "entries", &id, "llm", key]);
        }
    }
    Ok(())
}

#[test]
fn consent_is_bound_to_recipient() {
    let mut incoming = json!({"hooks_auto_accept":true,"plugins":{"entries":{
        "a":{"llm":{"allow_task_override":true,"model":"keep"},"granted_capabilities":["x"]}
    }}});
    let local = json!({"plugins":{"entries":{"b":{"allow_tool_override":true}}}});
    reset_shared_consent(&mut incoming, Some(&local)).unwrap();
    assert!(incoming.get("hooks_auto_accept").is_none());
    assert_eq!(
        incoming["plugins"]["entries"]["a"],
        json!({"llm":{"model":"keep"}})
    );
    assert_eq!(
        incoming["plugins"]["entries"]["b"]["allow_tool_override"],
        true
    );
}
