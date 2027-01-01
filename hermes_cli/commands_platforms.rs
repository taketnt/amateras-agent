//! Slack projection of the gateway command registry.
use super::commands::CommandDef;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const RESERVED: &[&str] = &[
    "me",
    "status",
    "away",
    "dnd",
    "shrug",
    "remind",
    "msg",
    "feed",
    "who",
    "collapse",
    "expand",
    "leave",
    "join",
    "open",
    "search",
    "topic",
    "mute",
    "pro",
    "shortcuts",
];

const SUBCOMMAND_ONLY: &[&str] = &[
    "billing",
    "moa",
    "debug",
    "init",
    "version",
    "diff",
    "update",
    "refine",
    "review",
    "pause",
    "whoami",
    "platforms",
    "insights",
    "login",
    "discard",
    "autoprune",
];

pub const SLACK_REQUEST_URL: &str = "https://amateras-agent.local/slack/commands";

pub fn sanitize_slack_name(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '-' | '_'))
        .collect::<String>()
        .trim_matches(['-', '_'])
        .chars()
        .take(32)
        .collect()
}

pub fn slack_native_slashes(
    registry: &[CommandDef<'_>],
    enabled_gates: &[&str],
    plugins: &[CommandDef<'_>],
) -> Vec<(String, String, String)> {
    let mut seen = HashSet::from([String::from("amateras")]);
    let mut out = vec![(
        String::from("amateras"),
        String::from("Chat with Amateras or run a gateway command"),
        String::from("[subcommand] [args]"),
    )];
    let mut add = |name: &str, description: &str, hint: &str| {
        let name = sanitize_slack_name(name);
        if out.len() >= 50
            || name.is_empty()
            || RESERVED.contains(&name.as_str())
            || SUBCOMMAND_ONLY.contains(&name.as_str())
            || !seen.insert(name.clone())
        {
            return;
        }
        out.push((
            name,
            description.chars().take(140).collect(),
            hint.chars().take(100).collect(),
        ));
    };
    let available = registry.iter().filter(|cmd| {
        cmd.gateway_config_gate
            .is_none_or(|key| enabled_gates.contains(&key))
    });
    for cmd in available.clone() {
        add(cmd.name, cmd.description, cmd.args_hint);
    }
    for cmd in available {
        for alias in cmd.aliases {
            add(
                alias,
                &format!("Alias for /{}: {}", cmd.name, cmd.description),
                cmd.args_hint,
            );
        }
    }
    for plugin in plugins {
        add(plugin.name, plugin.description, plugin.args_hint);
    }
    out
}

pub fn slack_app_manifest(
    registry: &[CommandDef<'_>],
    enabled_gates: &[&str],
    plugins: &[CommandDef<'_>],
    request_url: &str,
) -> Value {
    let slashes: Vec<_> = slack_native_slashes(registry, enabled_gates, plugins)
        .into_iter()
        .map(|(name, mut description, usage)| {
            if description.is_empty() {
                description = format!("Run the /{name} command");
            }
            let mut entry = json!({
                "command":format!("/{name}"),
                "description":description,
                "should_escape":false,
                "url":request_url
            });
            if !usage.is_empty() {
                entry["usage_hint"] = json!(usage);
            }
            entry
        })
        .collect();
    json!({"features":{"slash_commands":slashes}})
}

pub fn slack_subcommand_map(
    registry: &[CommandDef<'_>],
    enabled_gates: &[&str],
    plugins: &[CommandDef<'_>],
    retired: &[&str],
) -> HashMap<String, String> {
    let mut mapping = HashMap::new();
    for cmd in registry {
        if cmd
            .gateway_config_gate
            .is_some_and(|key| !enabled_gates.contains(&key))
        {
            continue;
        }
        for name in std::iter::once(cmd.name).chain(cmd.aliases.iter().copied()) {
            mapping.insert(name.to_owned(), format!("/{name}"));
        }
    }
    for name in plugins
        .iter()
        .map(|p| p.name)
        .chain(retired.iter().copied())
    {
        mapping
            .entry(name.to_owned())
            .or_insert_with(|| format!("/{name}"));
    }
    mapping
}

crate::hermes_cli::config::readers! {
    MenuCfg {
        priority_mode,
        priority,
    }
}

crate::native::patterns::compiled!(TG_INVALID_CHARS_PATTERN, r#"[^a-z0-9_]"#);

crate::native::patterns::compiled!(TG_MULTI_UNDERSCORE_PATTERN, r#"_{2,}"#);

crate::native::patterns::compiled!(SLACK_INVALID_CHARS_PATTERN, r#"[^a-z0-9_\-]"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        description => "",
        name => "",
        skill_md_path => "",
    }
}

pub const CMD_NAME_LIMIT: usize = 32;
pub const DEFAULT_TELEGRAM_MENU_MAX_COMMANDS: usize = 60;
pub const TELEGRAM_BOT_API_MAX_COMMANDS: usize = 100;
pub const SLACK_MAX_SLASH_COMMANDS: usize = 50;
pub const SLACK_NAME_LIMIT: usize = 32;

crate::native::inputs::fields! {
    @module runtime_inputs;
    MenuCfg {
        priority_mode || "prepend",
    }
    Meta {
        args_hint || "",
        description,
    }
}

crate::native::inputs::required! {
    MenuCfg {
        priority,
        priority_mode,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    MenuCfg {
        priority,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_usage_hint ["usage_hint"],
    }
}

crate::native::inputs::normalized! {
    MenuCfg {
        priority_mode_strip_lower ["priority_mode"] trim_lower true true => "prepend",
    }
}
