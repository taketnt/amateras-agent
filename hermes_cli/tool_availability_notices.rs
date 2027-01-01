//! Summarize unavailable tools from an existing local inventory.
use crate::tools::{registry::Names, toolsets::Toolsets};
use serde_json::Value;

pub fn filter_to_enabled_toolsets(
    unavailable: &[Value],
    enabled: &Names,
    catalog: &Toolsets,
) -> Vec<Value> {
    if enabled.iter().all(String::is_empty) {
        return unavailable.to_vec();
    }
    let tools: Names = enabled
        .iter()
        .filter(|n| !n.is_empty())
        .flat_map(|name| catalog.resolve_toolset(name))
        .collect();
    unavailable
        .iter()
        .filter(|item| {
            item["name"]
                .as_str()
                .is_some_and(|n| !n.is_empty() && enabled.contains(n))
                || item["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|tool| tools.contains(tool))
        })
        .cloned()
        .collect()
}

pub fn current_terminal_backend(config: &Value) -> &str {
    config["env_type"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or("local")
}

pub fn tool_availability_warning_lines(
    unavailable: &[Value],
    terminal_reason: Option<&str>,
    terminal_backend: &str,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut generic = Vec::new();
    for item in unavailable {
        let name = item["name"].as_str().unwrap_or_default();
        match name {
            "terminal" => {
                let detail = terminal_reason
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                lines.push(format!(
                    "⚠ Terminal backend '{terminal_backend}' is unavailable{detail}. Run `amateras doctor`."
                ));
            }
            "web" => lines.push(
                "⚠ Web search is off. Configure Exa for web search and content retrieval.".into(),
            ),
            _ => {
                let keys = item["env_vars"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>();
                if !keys.is_empty() {
                    generic.push(format!("   • {name} ({})", keys.join(", ")));
                }
            }
        }
    }
    if !generic.is_empty() {
        lines.push("⚠ Some tools are disabled because API keys are missing.".into());
        lines.extend(generic);
        lines.push("   Run `amateras setup tools` to configure.".into());
    }
    lines
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        env_vars,
        name || "",
        tools,
    }
}

crate::native::inputs::required! {
    Item {
        env_vars,
        name,
    }
}

crate::native::inputs::checks! {
    Item {
        has_env_vars ["env_vars"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn web_has_only_the_adopted_provider_and_does_not_display_secrets() {
        let unavailable = [
            json!({"name":"web","env_vars":["IGNORED"],"value":"hidden"}),
            json!({"name":"other","env_vars":["OTHER_KEY"]}),
        ];
        let enabled = Names::from(["web".into()]);
        let selected = filter_to_enabled_toolsets(&unavailable, &enabled, &Toolsets::default());
        let lines = tool_availability_warning_lines(&selected, None, "local");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("Exa"));
        assert!(!lines[0].contains("hidden"));
    }
}
