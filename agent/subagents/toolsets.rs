//! A child can only narrow the host's already authorized tool names.
use std::collections::{BTreeMap, BTreeSet};
pub const DELEGATE_BLOCKED_TOOLS: [&str; 6] = [
    "delegate_task",
    "clarify",
    "memory",
    "send_message",
    "cronjob_manage",
    "desktop_project",
];
pub const DEFAULT_TOOLSETS: [&str; 3] = ["terminal", "file", "web"];
pub type Names = BTreeSet<String>;
pub type Catalog = BTreeMap<String, Names>;
pub fn child_role(
    requested: &[String],
    orchestrator: bool,
    depth: usize,
    max_spawn: usize,
) -> &'static str {
    if orchestrator
        && depth < max_spawn
        && (requested.is_empty() || requested.iter().any(|s| s == "delegation"))
    {
        "orchestrator"
    } else {
        "leaf"
    }
}
#[derive(Default)]
pub struct ChildTools {
    pub enabled: Names,
    pub disabled: Names,
    pub tools: Names,
}
pub fn resolve_child_toolsets(
    catalog: &Catalog,
    parent: &Names,
    disabled: &Names,
    authorized: &Names,
    requested: &[String],
    role: &str,
    inherit_mcp: bool,
) -> ChildTools {
    let mut out = ChildTools {
        disabled: disabled.clone(),
        ..Default::default()
    };
    out.disabled.insert("kanban".into());
    let orchestrator = role == "orchestrator";
    let blocked =
        |s: &str| DELEGATE_BLOCKED_TOOLS.contains(&s) && !(orchestrator && s == "delegate_task");
    for (n, names) in catalog {
        if !names.is_empty() && names.iter().all(|s| blocked(s)) {
            out.disabled.insert(n.clone());
        }
    }
    let forbidden: Names = out
        .disabled
        .iter()
        .filter_map(|n| catalog.get(n))
        .flatten()
        .cloned()
        .collect();
    let available: Names = parent
        .iter()
        .filter_map(|n| catalog.get(n))
        .flatten()
        .filter(|t| authorized.contains(*t) && !forbidden.contains(*t) && !blocked(t))
        .cloned()
        .collect();
    for (n, names) in catalog {
        if names.is_empty() || out.disabled.contains(n) {
            continue;
        }
        let explicit = requested.contains(n);
        let inherited =
            parent.contains(n) && (requested.is_empty() || (inherit_mcp && n.starts_with("mcp-")));
        if !inherited && !(explicit && (parent.contains(n) || names.is_subset(&available))) {
            continue;
        }
        let before = out.tools.len();
        out.tools.extend(names.intersection(&available).cloned());
        if out.tools.len() > before || !names.is_disjoint(&available) {
            out.enabled.insert(n.clone());
        }
    }
    out
}
pub fn route_cap_error(catalog: &Catalog, cap: &[String], resolved: &ChildTools) -> Option<String> {
    if cap.iter().any(|n| {
        resolved.enabled.contains(n)
            && catalog
                .get(n)
                .is_some_and(|set| !set.is_disjoint(&resolved.tools))
    }) {
        None
    } else {
        Some(format!(
            "No permitted tool is available for this route ({})",
            cap.join(", ")
        ))
    }
}

crate::native::inputs::required! {
    Spec {
        includes,
        tools,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ChildToolsets {
        delegation ["delegation"],
    }
    ToolList {
        delegation ["delegation"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Defn {
        tools,
    }
}
