//! Tool availability based on supplied facts. No command execution or dependency installation.
use super::doctor_report::{Finding, Report};
use serde_json::Value;

pub fn is_kanban_worker_env_gate(item: &Value, worker: bool) -> bool {
    !worker
        && item["name"] == "kanban"
        && item["tools"].as_array().is_some_and(|tools| {
            !tools.is_empty()
                && tools
                    .iter()
                    .all(|t| t.as_str().is_some_and(|s| s.starts_with("kanban_")))
        })
}

pub fn apply_doctor_tool_availability_overrides(
    available: &mut Vec<String>,
    unavailable: &mut Vec<Value>,
    worker: bool,
) {
    unavailable.retain(|item| {
        if !is_kanban_worker_env_gate(item, worker) {
            return true;
        }
        if !available.iter().any(|s| s == "kanban") {
            available.push("kanban".into());
        }
        false
    });
}

pub fn missing_api_key_toolsets_for_summary<'a>(
    unavailable: &'a [Value],
    enabled: Option<&[String]>,
) -> Vec<&'a Value> {
    unavailable
        .iter()
        .filter(|item| {
            let gated = item["name"] == "image_gen"
                || ["env_vars", "missing_vars"].iter().any(|&k| {
                    item[k].as_array().is_some_and(|a| !a.is_empty())
                        || item[k].as_str().is_some_and(|s| !s.is_empty())
                });
            gated && enabled.is_none_or(|list| list.iter().any(|s| item["name"] == s.as_str()))
        })
        .collect()
}

#[derive(Default)]
pub struct ToolFacts {
    pub git: Option<bool>,
    pub git_clt_stub: bool,
    pub rg: Option<bool>,
    pub container_runtime: Option<bool>,
    pub container_reachable: Option<bool>,
    pub ssh_host_configured: Option<bool>,
    pub ssh_reachable: Option<bool>,
    pub chromium: Option<bool>,
    pub lightpanda: Option<bool>,
    pub node: Option<bool>,
    pub exa_search: Option<bool>,
    pub exa_extract: Option<bool>,
    pub available: Vec<String>,
    pub unavailable: Vec<Value>,
    pub enabled: Option<Vec<String>>,
    pub kanban_worker: bool,
}

pub fn check_tools(r: &mut Report, cfg: &Value, facts: &ToolFacts) -> Finding {
    let mut f = Finding::default();
    for (label, present) in [
        ("git", facts.git),
        ("ripgrep", facts.rg),
        ("Node.js", facts.node),
        ("Chromium", facts.chromium),
        ("Lightpanda", facts.lightpanda),
        ("Web search (Exa)", facts.exa_search),
        ("Web extract (Exa)", facts.exa_extract),
    ] {
        if label == "git" && facts.git_clt_stub {
            r.check_warn("git", "Command Line Tools stub only");
        } else if let Some(ok) = present {
            r.check_bool(
                ok,
                (label, ""),
                (label, "not configured or unavailable"),
                false,
            );
        }
    }
    let backend = cfg["terminal"]["backend"].as_str().unwrap_or("local");
    let requirement = match backend {
        "docker" => Some((
            "Docker or Podman",
            facts.container_runtime,
            facts.container_reachable,
        )),
        "ssh" => Some(("SSH", facts.ssh_host_configured, facts.ssh_reachable)),
        "local" => None,
        _ => {
            r.check_warn("Terminal backend", "no diagnostic available");
            None
        }
    };
    if let Some((label, installed, reachable)) = requirement {
        match (installed, reachable) {
            (Some(false), _) => r.fail_and_issue(
                label,
                "not configured",
                "Review terminal setup",
                &mut f.manual_issues,
            ),
            (_, Some(false)) => r.fail_and_issue(
                label,
                "unreachable",
                "Check terminal backend availability",
                &mut f.manual_issues,
            ),
            (Some(true), Some(true)) => r.check_ok(label, "reachable"),
            _ => r.check_info("Terminal connectivity not checked"),
        }
    }
    let (mut available, mut unavailable) = (facts.available.clone(), facts.unavailable.clone());
    apply_doctor_tool_availability_overrides(&mut available, &mut unavailable, facts.kanban_worker);
    r.check_info(&format!(
        "Toolsets available: {}, unavailable: {}",
        available.len(),
        unavailable.len()
    ));
    let missing = missing_api_key_toolsets_for_summary(&unavailable, facts.enabled.as_deref());
    if !missing.is_empty() {
        r.check_warn("Enabled toolsets need setup", &missing.len().to_string());
    }
    f
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
        Input::new("BROWSER_CDP_URL", InputType::Text, None),
        Input::new("DAYTONA_API_KEY", InputType::Text, None),
        Input::new("TERMINAL_CONTAINER_DISK", InputType::Text, None),
        Input::new("TERMINAL_CONTAINER_PERSISTENT", InputType::Flag, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
        Input::new("TERMINAL_SSH_HOST", InputType::Text, None),
        Input::new("TERMINAL_VERCEL_RUNTIME", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        browser_cdp_url ["browser", "cdp_url"],
        browser_engine ["browser", "engine"],
        browser_cloud_provider ["browser", "cloud_provider"],
    }
}

pub fn matches_builtin_terminal_backends(value: &str) -> bool {
    matches!(
        value,
        "local" | "docker" | "modal" | "managed_modal" | "daytona" | "vercel_sandbox" | "ssh"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        missing_vars,
        name,
        tools || [],
    }
}

crate::native::inputs::required! {
    Item {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Available {
        web ["web"],
    }
    UpdatedAvailable {
        kanban ["kanban"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        missing_vars_or_env_vars ["missing_vars", "env_vars"],
        missing_vars_or_env_vars_or_name ["missing_vars", "env_vars", "name"],
    }
}

crate::native::inputs::checks! {
    Item {
        name_is_kanban ["name"] eq => "kanban",
        name_is_not_web ["name"] ne => "web",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn worker_only_tools_are_not_missing_credentials() {
        let row = json!({"name":"kanban","tools":["kanban_read"]});
        assert!(!is_kanban_worker_env_gate(&row, true));
        let mut missing = vec![row.clone(), row, json!({"name":"kanban","tools":[]})];
        let mut ok = Vec::new();
        apply_doctor_tool_availability_overrides(&mut ok, &mut missing, false);
        assert_eq!(ok, ["kanban"]);
        assert_eq!(missing.len(), 1);
    }

    #[test]
    fn respects_disabled_toolsets() {
        let items = [
            json!({"name":"image_gen"}),
            json!({"name":"web","env_vars":["EXA_API_KEY"]}),
        ];
        assert_eq!(missing_api_key_toolsets_for_summary(&items, None).len(), 2);
        assert!(missing_api_key_toolsets_for_summary(&items, Some(&[])).is_empty());
    }
}
