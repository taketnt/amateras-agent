//! Host-selected tool groups, bundles, aliases and per-session restrictions.
use super::{
    mcp::models::mcp_server_enabled,
    registry::{Names, ToolRegistry},
};
use serde_json::Value;
use std::collections::BTreeMap;
pub const CLIENT_SURFACE_TOOLSETS: [&str; 3] = ["project", "desktop_ui", "catalog"];
#[derive(Default, Clone)]
pub struct Toolset {
    pub description: String,
    pub tools: Names,
    pub includes: Names,
    pub platforms: Names,
    pub bundle: bool,
}
#[derive(Clone, Default)]
pub struct Toolsets {
    groups: BTreeMap<String, Toolset>,
    core: Names,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ToolSelectionKey {
    pub enabled: Option<Names>,
    pub disabled: Names,
}
pub fn tool_selection_key(enabled: Option<&[String]>, disabled: &[String]) -> ToolSelectionKey {
    ToolSelectionKey {
        enabled: enabled.map(|v| v.iter().cloned().collect()),
        disabled: disabled.iter().cloned().collect(),
    }
}
fn names(raw: &str) -> Names {
    raw.split_whitespace().map(str::to_owned).collect()
}
pub(crate) fn strings(v: &Value) -> Names {
    if let Some(s) = v.as_str() {
        return s
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
pub fn enabled_mcp_server_names(cfg: &Value) -> Names {
    cfg["mcp_servers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.iter())
        .filter(|(_, v)| v.is_object() && mcp_server_enabled(v))
        .map(|(k, _)| k.clone())
        .collect()
}
/// A display row is restricted to the names visible in this session. The
/// canonical name is kept separate for commands and is not sent to clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryRow {
    pub canonical: String,
    pub description: String,
    pub tools: Names,
    pub enabled: bool,
}

impl Toolsets {
    /// Resolve static includes, registry overlays and aliases against the
    /// same route. Never probe tools or reveal names from a different scope.
    pub fn inventory(
        registry: &ToolRegistry,
        session: &str,
        platform: &str,
        visible: &Names,
        key: &ToolSelectionKey,
    ) -> BTreeMap<String, InventoryRow> {
        let groups = Self::for_session(registry, session);
        let builtin = Self::builtin();
        let mut allowed = registry.get_all_tool_names(session);
        let gated = groups.session_platform_tool_drops(platform);
        allowed.retain(|name| visible.contains(name) && !gated.contains(name));
        let registered: Names = allowed
            .iter()
            .filter_map(|name| {
                registry
                    .get_toolset_for_tool(name, session)
                    .map(str::to_owned)
            })
            .collect();
        let mut display = BTreeMap::new();
        for (alias, target) in registry.aliases() {
            if registered.contains(target)
                && !builtin.groups.contains_key(alias)
                && !registered.contains(alias)
            {
                display.entry(target.as_str()).or_insert(alias.as_str());
            }
        }
        let mut rows = BTreeMap::new();
        for canonical in builtin.groups.keys().chain(
            registered
                .iter()
                .filter(|n| !builtin.groups.contains_key(*n)),
        ) {
            let group = &groups.groups[canonical];
            if !group.platforms.is_empty() && !group.platforms.contains(platform) {
                continue;
            }
            let tools: Names = groups
                .resolve_toolset(canonical)
                .intersection(&allowed)
                .cloned()
                .collect();
            if tools.is_empty() {
                continue;
            }
            let builtin_group = builtin.groups.contains_key(canonical);
            let name = if builtin_group {
                canonical.as_str()
            } else {
                display
                    .get(canonical.as_str())
                    .copied()
                    .unwrap_or(canonical)
            };
            let matches = |names: &Names| {
                names.contains(canonical)
                    || names.contains(name)
                    || registry
                        .aliases()
                        .iter()
                        .any(|(alias, target)| target == canonical && names.contains(alias))
            };
            let enabled =
                key.enabled.as_ref().is_none_or(|names| {
                    names.contains("*") || names.contains("all") || matches(names)
                }) && !matches(&key.disabled);
            let description = if builtin_group {
                group.description.clone()
            } else if name != canonical || canonical.starts_with("mcp-") {
                format!(
                    "MCP server '{}' tools",
                    name.strip_prefix("mcp-").unwrap_or(name)
                )
            } else {
                format!("Plugin toolset: {name}")
            };
            rows.insert(
                name.to_owned(),
                InventoryRow {
                    canonical: canonical.clone(),
                    description,
                    tools,
                    enabled,
                },
            );
        }
        rows
    }

    /// Reserved even when the current route hides a tool or a plugin overrides it.
    pub fn builtin_tool_names() -> Names {
        let catalog = Self::builtin();
        let mut names = catalog.core;
        for group in catalog.groups.into_values() {
            names.extend(group.tools);
        }
        names
    }
    pub fn builtin() -> Self {
        let mut catalog = Self::default();
        for (key,tools) in [
            ("web","web_search web_extract"),("search","web_search"),("vision","vision_analyze"),
            ("video","video_analyze"),("image_gen","image_generate"),("video_gen","video_generate"),
            ("computer_use","computer_use"),("terminal","terminal process_manage"),("skills","skills_list skill_view skill_manage"),
            ("browser","browser_exec browser_cdp browser_dialog browser_vault"),("cronjob","cronjob_manage"),
            ("file","read_file write_file patch search_files"),("tts","text_to_speech"),("todo","todo_list"),("memory","memory"),
            ("context_engine",""),("session_search","session_search"),("connections","manage_connections"),
            ("project","desktop_project"),("bot_room",""),("catalog","manage_catalog"),("clarify","clarify"),
            ("code_execution","execute_code"),("delegation","delegate_task"),
            ("kanban","kanban_show kanban_list kanban_complete kanban_block kanban_request_review kanban_request_changes kanban_heartbeat kanban_comment kanban_create kanban_link kanban_unblock kanban_attach kanban_attach_url kanban_attachments"),
        ]{
            let tools=names(tools);
            if !matches!(key,"video"|"video_gen"|"project"|"catalog"|"bot_room"){catalog.core.extend(tools.clone());}
            let platforms=match key{"catalog"=>names("desktop"),"project"=>names("desktop tui"),_=>Names::new()};
            catalog.groups.insert(key.into(),Toolset{tools,description:key.into(),platforms,..Default::default()});
        }
        for (key, include) in [
            ("debugging", "terminal web file"),
            ("safe", "web vision image_gen"),
            ("web_tools", "web"),
            ("vision_tools", "vision"),
            ("image_tools", "image_gen"),
            ("skills_tools", "skills"),
            ("cronjob_tools", "cronjob"),
            ("file_tools", "file"),
            ("tts_tools", "tts"),
        ] {
            catalog.groups.insert(
                key.into(),
                Toolset {
                    includes: names(include),
                    ..Default::default()
                },
            );
        }
        catalog.groups.insert(
            "terminal_tools".into(),
            Toolset {
                tools: names("terminal"),
                ..Default::default()
            },
        );
        for key in [
            "coding",
            "amateras-cli",
            "amateras-api-server",
            "amateras-cron",
            "amateras-gateway",
            "amateras-slack",
            "amateras-a2a",
            "amateras-teams",
            "amateras-google-chat",
            "amateras-line",
        ] {
            let mut tools = catalog.core.clone();
            if matches!(key, "coding" | "amateras-api-server") {
                tools.retain(|n| {
                    !n.starts_with("kanban_")
                        && !matches!(n.as_str(), "text_to_speech" | "computer_use")
                });
                if key == "coding" {
                    tools.remove("image_generate");
                    tools.remove("cronjob_manage");
                } else {
                    tools.remove("clarify");
                }
            }
            catalog.groups.insert(
                key.into(),
                Toolset {
                    tools,
                    bundle: true,
                    ..Default::default()
                },
            );
        }
        catalog
    }
    pub fn for_session(registry: &ToolRegistry, session: &str) -> Self {
        let mut catalog = Self::builtin();
        for (n, entry) in registry.get_all_entries(session) {
            catalog
                .groups
                .entry(entry.toolset.clone())
                .or_default()
                .tools
                .insert(n);
        }
        for (alias, target) in registry.aliases() {
            catalog
                .groups
                .entry(alias.clone())
                .or_default()
                .includes
                .insert(target.clone());
        }
        catalog
    }
    pub fn get_toolset(&self, key: &str) -> Option<&Toolset> {
        self.groups.get(key)
    }
    pub fn get_toolset_names(&self) -> Names {
        self.groups.keys().cloned().collect()
    }
    pub fn validate_toolset(&self, key: &str) -> bool {
        matches!(key, "all" | "*") || self.groups.contains_key(key)
    }
    pub fn create_custom_toolset(&mut self, key: &str, group: Toolset) -> Result<(), &'static str> {
        if key.trim().is_empty() || self.validate_toolset(key) {
            return Err("duplicate or invalid toolset");
        }
        self.groups.insert(key.into(), group);
        Ok(())
    }
    pub fn resolve_toolset(&self, name: &str) -> Names {
        let mut result = Names::new();
        let mut seen = Names::new();
        let mut stack = vec![name.to_owned()];
        while let Some(n) = stack.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            if matches!(n.as_str(), "*" | "all") {
                stack.extend(
                    self.groups
                        .iter()
                        .filter(|(_, g)| g.platforms.is_empty())
                        .map(|(k, _)| k.clone()),
                );
            } else if let Some(g) = self.groups.get(&n) {
                result.extend(g.tools.iter().cloned());
                stack.extend(g.includes.iter().cloned());
            }
        }
        result
    }
    pub fn session_platform_tool_drops(&self, platform: &str) -> Names {
        self.groups
            .iter()
            .filter(|(_, g)| !g.platforms.is_empty() && !g.platforms.contains(platform))
            .flat_map(|(n, _)| self.resolve_toolset(n))
            .collect()
    }
    pub fn select_tool_names(&self, key: &ToolSelectionKey, platform: &str) -> Names {
        let mut out = match &key.enabled {
            None => self.resolve_toolset("all"),
            Some(enabled) => enabled
                .iter()
                .flat_map(|g| self.resolve_toolset(g))
                .collect(),
        };
        for group in &key.disabled {
            let bundle = self.groups.get(group).is_some_and(|g| g.bundle);
            for tool in self.resolve_toolset(group) {
                if !bundle || !self.core.contains(&tool) {
                    out.remove(&tool);
                }
            }
        }
        for tool in self.session_platform_tool_drops(platform) {
            out.remove(&tool);
        }
        out
    }
    pub fn is_parked_mcp_tool_selected(
        &self,
        name: &str,
        server: &str,
        platform: &str,
        key: &ToolSelectionKey,
    ) -> bool {
        let mut projected = self.clone();
        projected
            .groups
            .entry(format!("mcp-{server}"))
            .or_default()
            .tools
            .insert(name.into());
        projected.select_tool_names(key, platform).contains(name)
    }
    pub fn for_platform(
        &self,
        cfg: &Value,
        platform: &str,
        include_default_mcp: bool,
    ) -> ToolSelectionKey {
        let raw = &cfg["platform_toolsets"][platform];
        let default = match platform {
            "api_server" => "api-server",
            "google_chat" => "google-chat",
            "msteams" => "teams",
            v => v,
        };
        let mut enabled: Names =
            crate::hermes_cli::toolset_validation::parse_platform_toolsets_value(raw)
                .map(|names| names.into_iter().filter(|s| !s.is_empty()).collect())
                .unwrap_or_else(|| Names::from([format!("amateras-{default}")]));
        let suppress = enabled.remove("no_mcp");
        let active = enabled_mcp_server_names(cfg);
        let mut disabled = strings(&cfg["agent"]["disabled_toolsets"]);
        let servers: Names = cfg["mcp_servers"]
            .as_object()
            .into_iter()
            .flat_map(|s| s.keys().cloned())
            .collect();
        let explicit = servers
            .iter()
            .any(|s| enabled.contains(s) || enabled.contains(&format!("mcp-{s}")));
        let implicit = include_default_mcp && !enabled.is_empty() && !explicit;
        for s in &servers {
            let group = format!("mcp-{s}");
            let wanted = enabled.remove(s) | enabled.remove(&group);
            if !suppress && active.contains(s) && (wanted || implicit) {
                enabled.insert(group);
            } else {
                disabled.insert(group);
            }
        }
        if suppress {
            disabled.extend(
                self.groups
                    .keys()
                    .filter(|k| k.starts_with("mcp-"))
                    .cloned(),
            );
        }
        ToolSelectionKey {
            enabled: Some(enabled),
            disabled,
        }
    }
    pub fn toolsets_within_platform(
        &self,
        requested: &[String],
        key: &ToolSelectionKey,
        platform: &str,
    ) -> Vec<String> {
        let permitted = self.select_tool_names(key, platform);
        requested
            .iter()
            .filter(|g| {
                let tools = self.resolve_toolset(g);
                !tools.is_empty() && tools.is_subset(&permitted)
            })
            .cloned()
            .collect()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Config {
        known_builtin_toolsets,
        known_plugin_toolsets => {},
        platform_toolsets,
        toolsets,
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
        mcp_servers,
    }
}

pub fn matches_default_off_toolsets(value: &str) -> bool {
    matches!(
        value,
        "spotify"
            | "discord"
            | "discord_admin"
            | "video"
            | "video_gen"
            | "x_search"
            | "a2a"
            | "kanban"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Tool {
        function || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
        known_builtin_toolsets || {},
        platform_toolsets || {},
        toolsets || [],
    }
}

crate::native::inputs::required! {
    Fn {
        name,
        parameters,
    }
    IncDef {
        tools,
    }
    Retired {
        tools,
    }
    Spec {
        platforms,
        tools,
    }
    Td {
        function,
    }
    TsDef {
        tools,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Enabled {
        kanban ["kanban"],
    }
    Fields {
        code ["code"],
        device ["device"],
    }
    IncDef {
        tools ["tools"],
    }
    Spec {
        platforms ["platforms"],
    }
    ToolsetNames {
        no_mcp ["no_mcp"],
    }
    TsDef {
        tools ["tools"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    TsDef {
        includes_or_posture ["includes", "posture"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        known_plugin_toolsets => {},
        mcp_servers,
    }
    Toolset {
        includes => [],
        tools => [],
    }
    TsDef {
        posture,
    }
}
