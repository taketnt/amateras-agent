//! Catalog-only CLI output. No session is created and no tool is dispatched.
use crate::approval::context::ApprovalContext;
use crate::tools::{
    registry::{Names, ToolRegistry},
    schemas::{get_tool_definitions, BuildOptions, SchemaHost},
    toolsets::{ToolSelectionKey, Toolsets},
};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn selection(args: &Value, config: &Value, catalog: &Toolsets) -> ToolSelectionKey {
    let requested = match &args["toolsets"] {
        Value::Array(parts) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    if requested.trim().is_empty() {
        return catalog.for_platform(config, "cli", true);
    }
    let enabled = requested
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    ToolSelectionKey {
        enabled: Some(enabled),
        disabled: Names::new(),
    }
}

fn summary(description: &str) -> &str {
    let line = description.split('\n').next().unwrap_or_default();
    line.find(". ").map_or(line, |i| &line[..=i])
}

fn render_tools(
    tools: &[Value],
    group: impl Fn(&str) -> String,
    t: &dyn Fn(&str, usize) -> String,
) -> String {
    if tools.is_empty() {
        return format!("{}\n", t("cli.tools.none_available", 0));
    }
    let mut groups = BTreeMap::<String, Vec<_>>::new();
    for entry in tools {
        let f = &entry["function"];
        let name = f["name"].as_str().unwrap_or_default();
        let desc = summary(f["description"].as_str().unwrap_or_default());
        groups.entry(group(name)).or_default().push((name, desc));
    }
    let mut out = format!("{}\n", t("cli.tools.header", 0));
    for (name, mut rows) in groups {
        out.push_str(&format!("\n  [{name}]\n"));
        rows.sort_by_key(|(tool, _)| *tool);
        for (tool, desc) in rows {
            out.push_str(&format!("    * {tool:<20} - {desc}\n"));
        }
    }
    out.push_str(&format!("\n  {}\n", t("cli.tools.total", tools.len())));
    out
}

/// The returned text is the complete standard output for a successful listing.
pub fn print_tool_listing(
    args: &Value,
    config: &Value,
    registry: &mut ToolRegistry,
    host: &dyn SchemaHost,
    t: &dyn Fn(&str, usize) -> String,
) -> Result<String, &'static str> {
    let ctx = ApprovalContext {
        session_key: "cli:catalog".into(),
        platform: "cli".into(),
        ..Default::default()
    };
    let catalog = Toolsets::for_session(registry, &ctx.session_key);
    let key = selection(args, config, &catalog);
    if args["list_tools"] == true {
        let options = BuildOptions {
            selection: key,
            skip_tool_search_assembly: true,
            ..Default::default()
        };
        let definitions = get_tool_definitions(registry, &ctx, &options, host)?;
        return Ok(render_tools(
            &definitions.tools,
            |name| {
                registry
                    .get_toolset_for_tool(name, &ctx.session_key)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unknown")
                    .to_owned()
            },
            t,
        ));
    }
    let enabled = key.enabled.unwrap_or_default();
    let mut out = format!("{}\n", t("cli.toolsets.header", 0));
    for name in catalog.get_toolset_names() {
        if let Some(info) = catalog.get_toolset(&name) {
            let marker = if enabled.contains(&name) {
                "(*)"
            } else {
                "   "
            };
            let count = catalog.resolve_toolset(&name).len();
            out.push_str(&format!(
                "  {marker} {name:<18} [{count:>2} tools] - {}\n",
                info.description
            ));
        }
    }
    let legend = t("cli.toolsets.currently_enabled_legend", 0);
    out.push_str(&format!("\n  {legend}\n"));
    Ok(out)
}

crate::hermes_cli::config::readers! {
    Config {
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
}

crate::native::inputs::required! {
    Info {
        description,
        tool_count,
    }
    Item {
        function,
    }
    Tool {
        function,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_selection_replaces_profile() {
        let args = json!({"toolsets":["b,a"," b",""]});
        let cfg = json!({"agent":{"disabled_toolsets":["b"]}});
        let key = selection(&args, &cfg, &Toolsets::default());
        assert_eq!(key.enabled, Some(Names::from(["a".into(), "b".into()])));
        assert!(key.disabled.is_empty());
    }

    #[test]
    fn sorted_by_group_then_name() {
        let tools = [
            json!({"function":{"name":"z","description":"First. Second"}}),
            json!({"function":{"name":"a","description":"One\nTwo"}}),
        ];
        let out = render_tools(&tools, |_| "g".into(), &|k, n| format!("{k}:{n}"));
        assert!(out.find("* a").unwrap() < out.find("* z").unwrap());
        assert!(out.contains("First.\n"));
        assert!(!out.contains("Two"));
        assert!(out.ends_with("cli.tools.total:2\n"));
    }
}
