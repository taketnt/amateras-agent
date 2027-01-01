use super::plugins_discovery::Manifest;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct Registrations {
    pub active: BTreeMap<String, BTreeSet<String>>,
    pub missing_dependencies: BTreeSet<String>,
}

pub fn plugin_activation_summary(manifest: &Manifest, registered: &Registrations) -> Value {
    let mut now = BTreeMap::<&str, BTreeSet<String>>::new();
    let mut later = BTreeMap::<&str, BTreeSet<String>>::new();
    for (kind, names) in &registered.active {
        for name in names {
            let (dest, group) = match kind.as_str() {
                "command" => (&mut now, "gateway_commands"),
                "hook"
                    if matches!(
                        name.as_str(),
                        "transform_llm_output"
                            | "transform_tool_result"
                            | "transform_terminal_output"
                            | "pre_gateway_dispatch"
                            | "gateway_platform_event"
                            | "pre_command"
                    ) =>
                {
                    (&mut now, "gateway_transforms")
                }
                "hook" => (&mut now, "hooks"),
                "locale" => (&mut now, "locales"),
                "platform_handler" => (&mut now, "callbacks"),
                "slack_action_handler" => {
                    now.entry("callbacks")
                        .or_default()
                        .insert(format!("slack:{name}"));
                    continue;
                }
                "tool" => (&mut later, "tools"),
                "system_prompt_section" => (&mut later, "prompt"),
                "portable_mcp" => (&mut later, "mcp_servers"),
                _ => continue,
            };
            dest.entry(group).or_default().insert(name.clone());
        }
    }
    for tool in &manifest.provides_tools {
        later.entry("tools").or_default().insert(tool.clone());
    }
    let mut result =
        json!({"key":manifest.key,"name":manifest.name,"activated_now":now,"deferred":later});
    if !registered.missing_dependencies.is_empty() {
        result["missing_dependencies"] = json!(registered.missing_dependencies);
    }
    result
}

pub fn find_activation<'a>(items: &'a [Value], name: &str) -> Option<&'a Value> {
    items.iter().find(|item| {
        item["name"] == name
            || item["key"]
                .as_str()
                .is_some_and(|key| key == name || key.rsplit('/').next() == Some(name))
    })
}

#[test]
fn tool_registration_is_deferred_and_deduplicated() {
    let mut m = super::plugins_discovery::sample("web/exa");
    m.provides_tools.push("search".into());
    let mut r = Registrations::default();
    r.active
        .insert("tool".into(), BTreeSet::from(["search".into()]));
    let row = plugin_activation_summary(&m, &r);
    assert_eq!(row["deferred"]["tools"], json!(["search"]));
    assert_eq!(row["activated_now"], json!({}));
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        name,
    }
    Result {
        activation || {},
        backend_error,
        gateway_reloaded,
        platforms_restarted,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        error || "no reason given",
        reloaded,
    }
}

crate::native::inputs::required! {
    Activation {
        key,
    }
    Backend {
        error,
    }
    Gaps {
        backend,
        gateway,
    }
    Kinds {
        command,
        locale,
    }
    Remount {
        failed,
        remounted,
    }
    Result {
        backend_error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Act {
        activated_now || {},
        dashboard_api_failed,
        deferred || {},
        live_now || {},
        load_error,
        missing_dependencies,
        missing_in || [],
    }
    Activation {
        deferred || {},
    }
    Backend {
        error,
    }
    Entry {
        key || "",
    }
    Kinds {
        command,
        locale,
        system_prompt_section,
    }
    Live {
        mcp_servers,
        skills,
    }
}

crate::native::inputs::assign! {
    Activation {
        set_dashboard_api_failed ["dashboard_api_failed"],
        set_deferred ["deferred"],
        set_live_now ["live_now"],
    }
    Deferred {
        set_mcp_servers ["mcp_servers"],
        set_prompt ["prompt"],
        set_tools ["tools"],
    }
    LiveNow {
        set_dashboard_apis ["dashboard_apis"],
    }
    Now {
        set_callbacks ["callbacks"],
        set_gateway_commands ["gateway_commands"],
        set_gateway_transforms ["gateway_transforms"],
        set_hooks ["hooks"],
        set_locales ["locales"],
        set_provider ["provider"],
    }
    Result {
        set_backend_error ["backend_error"],
        set_platforms_restarted ["platforms_restarted"],
    }
    Summary {
        set_load_error ["load_error"],
        set_missing_dependencies ["missing_dependencies"],
    }
}

crate::native::inputs::checks! {
    Kinds {
        has_command ["command"] truthy,
        has_locale ["locale"] truthy,
        has_system_prompt_section ["system_prompt_section"] truthy,
    }
    Result {
        has_backend_error ["backend_error"] truthy,
        has_gateway_reloaded ["gateway_reloaded"] truthy,
    }
}
