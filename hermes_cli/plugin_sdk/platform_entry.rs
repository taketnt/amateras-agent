//! Build registry metadata without loading credentials or opening a transport.
use crate::gateway::{
    platform_adapter::{AdapterFactory, CreateAdapter, PlatformSettings, PolicyEnv},
    platform_registry::PlatformEntry,
    webhook_targets::is_known_platform,
};
use serde_json::{json, Value};

pub fn required_env_names(manifest: &Value, declared: &[String]) -> Result<Vec<String>, String> {
    for name in declared {
        let listed = manifest["requires_env"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item.as_str().or_else(|| item["name"].as_str()) == Some(name.as_str()))
        });
        if name.is_empty() || !listed {
            return Err(format!("undeclared environment variable {name}"));
        }
    }
    Ok(declared.to_vec())
}

pub fn seed(
    home_env: &str,
    initial: Option<Value>,
    public_env: impl Fn(&str) -> Option<String>,
) -> Result<Option<Value>, String> {
    let mut seed = initial.unwrap_or_else(|| json!({}));
    let fields = seed.as_object_mut().ok_or("invalid platform seed")?;
    if !home_env.is_empty() {
        if let Some(id) = public_env(home_env).filter(|s| !s.trim().is_empty()) {
            fields.insert(
                "home_channel".into(),
                json!({
                    "chat_id": id.trim(),
                    "name": public_env(&format!("{home_env}_NAME")).unwrap_or_else(|| "Home".into()),
                    "thread_id": public_env(&format!("{home_env}_THREAD_ID")).filter(|s| !s.is_empty())
                }),
            );
        }
    }
    if fields.is_empty() {
        Ok(None)
    } else {
        Ok(Some(seed))
    }
}

pub fn platform_entry(
    spec: &Value,
    manifest: &Value,
    create: CreateAdapter,
    available: bool,
    configured: Option<fn(&PlatformSettings) -> bool>,
    standalone: bool,
) -> Result<PlatformEntry, String> {
    let name = spec["name"]
        .as_str()
        .filter(|n| is_known_platform(n))
        .ok_or("unsupported platform")?;
    let label = spec["label"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or("empty platform label")?;
    let required: Vec<String> = match spec.get("required_env") {
        None => vec![],
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| "invalid required_env")?,
    };
    let env = |key: &str| spec[key].as_str().unwrap_or_default().to_owned();
    let access = spec["access_policy"] == true;
    let mut policy = PolicyEnv::default();
    let mut all = env("allow_all_env");
    if access {
        if all.is_empty() {
            all = format!("{}_ALLOW_ALL_USERS", name.to_ascii_uppercase());
        }
        policy = PolicyEnv {
            dm_policy: env("dm_policy_env"),
            group_policy: env("group_policy_env"),
            allow_from: env("allowed_users_env"),
            group_allow_from: env("group_allowed_chats_env"),
            allow_all: all.clone(),
            case_insensitive: spec["access_policy_case_insensitive"] == true,
            wildcard: spec["access_policy_wildcard"] == true,
        };
    }
    let mut fields = json!({
        "name": name, "label": label, "source": "plugin",
        "required_env": required_env_names(manifest, &required)?,
        "cron_deliver_env_var": env("home_channel_env"),
        "allow_all_env": all,
        "is_connected_reads_config": configured.is_some()
    });
    if access {
        fields["own_policy_env"] = json!([policy.dm_policy, policy.group_policy]);
    }
    for key in [
        "allowed_users_env",
        "allow_bots_env",
        "group_allowed_chats_env",
        "allowlist_suppresses_pairing",
        "install_hint",
        "env_value_rules",
        "env_enable_credentials",
        "shared_env_prefixes",
    ] {
        if let Some(value) = spec.get(key) {
            fields[key] = value.clone();
        }
    }
    let traits = &spec["traits"];
    for key in [
        "max_message_length",
        "display_tier",
        "platform_hint",
        "pii_safe",
        "thread_reply_anchor",
        "opus_voice",
        "listen_port",
        "emoji",
    ] {
        if let Some(value) = traits.get(key) {
            fields[key] = value.clone();
        }
    }
    let mut attrs = json!({
        "splits_long_messages": traits["splits_long_messages"],
        "SUPPORTS_MESSAGE_EDITING": traits["supports_message_editing"],
        "typed_command_prefix": traits["command_prefix"],
        "supports_code_blocks": traits["supports_code_blocks"],
        "serial_receive_loop": traits["serial_receive_loop"],
        "serves_profile_prefix": traits["serves_profile_prefix"],
        "opus_voice": traits["opus_voice"]
    });
    if traits["max_message_length"].as_u64().unwrap_or(0) > 0 {
        attrs["MAX_MESSAGE_LENGTH"] = traits["max_message_length"].clone();
    }
    if let Some(dashboard) = spec["dashboard"].as_object() {
        for (key, output) in [
            ("label", "dashboard_label"),
            ("description", "dashboard_description"),
            ("docs_url", "docs_url"),
            ("env_vars", "dashboard_env_vars"),
        ] {
            if let Some(v) = dashboard.get(key) {
                fields[output] = v.clone();
            }
        }
    }
    if let Some(send) = spec["send_policy"].as_object().filter(|_| standalone) {
        fields["standalone_max_message_length"] = spec["send_policy"]["max_length"].clone();
        let mut projection = json!({
            "label": label, "forward_force_document": true,
            "sends_while_disabled": spec["send_policy"]["while_disabled"]
        });
        for key in ["media", "all_sends", "captionable", "text_direct"] {
            if let Some(v) = send.get(key) {
                projection[key] = v.clone();
            }
        }
        fields["standalone_send"] = projection;
    }
    Ok(PlatformEntry {
        name: name.into(),
        label: label.into(),
        metadata: fields,
        factory: Some(AdapterFactory {
            name: name.into(),
            create,
            cards: spec["cards"] == true,
            streaming_voice: spec["streaming_voice"] == true,
            access_policy: access,
            policy_env: policy,
            traits: attrs,
        }),
        deps_present: available,
        validate_config: configured,
    })
}

crate::native::inputs::required! {
    Fields {
        allow_all_env,
        own_policy_env,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Callbacks {
        binds_port,
        config_connected,
        configured,
        parse_target,
        seed,
        setup,
        standalone_send,
        target_ref_syntax,
    }
}

crate::native::inputs::assign! {
    Adapter {
        set_max_message_length ["MAX_MESSAGE_LENGTH"],
    }
    Entry {
        set_emoji ["emoji"],
    }
    Fields {
        set_allow_all_env ["allow_all_env"],
        set_binds_port_fn ["binds_port_fn"],
        set_config_connected_fn ["config_connected_fn"],
        set_env_enablement_fn ["env_enablement_fn"],
        set_is_connected ["is_connected"],
        set_is_connected_reads_config ["is_connected_reads_config"] => true,
        set_own_policy_env ["own_policy_env"],
        set_parse_target_ref_fn ["parse_target_ref_fn"],
        set_setup_fn ["setup_fn"],
        set_standalone_max_message_length ["standalone_max_message_length"],
        set_standalone_send ["standalone_send"],
        set_target_ref_syntax_fn ["target_ref_syntax_fn"],
    }
    Seed {
        set_home_channel ["home_channel"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_declared_environment_and_home_overrides() {
        let manifest = json!({"requires_env": ["A", "B"]});
        assert_eq!(required_env_names(&manifest, &["A".into()]).unwrap(), ["A"]);
        assert!(required_env_names(&manifest, &["C".into()]).is_err());
        let data = seed("HOME_ID", Some(json!({"enabled": true})), |key| {
            (key == "HOME_ID").then(|| " C1 ".into())
        })
        .unwrap()
        .unwrap();
        assert_eq!(data["home_channel"]["chat_id"], "C1");
        assert_eq!(data["home_channel"]["name"], "Home");
        assert!(data["home_channel"]["thread_id"].is_null());
        assert_eq!(data["enabled"], true);
    }
}
