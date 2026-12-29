use super::registry::{Names, ToolRegistry};
use serde_json::{json, Value};
use std::collections::BTreeMap;
/// Hidden tools never participate in availability probing.
pub fn unavailable_toolsets(
    registry: &mut ToolRegistry,
    session: &str,
    enabled: &Names,
    visible: impl Fn(&str) -> bool,
) -> Vec<Value> {
    let mut groups: BTreeMap<String, (Names, Vec<String>)> = BTreeMap::new();
    for (name, entry) in registry.get_all_entries(session) {
        if (!enabled.is_empty() && !enabled.contains(&entry.toolset)) || !visible(&name) {
            continue;
        }
        groups
            .entry(entry.toolset.clone())
            .or_insert_with(|| (entry.requires_env.clone(), Vec::new()))
            .1
            .push(name);
    }
    groups
        .into_iter()
        .filter_map(|(name, (env, tools))| {
            if tools.iter().any(|tool| registry.available(tool, session)) {
                return None;
            }
            Some(json!({"name":name,"env_vars":env,"tools":tools}))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::{Owner, ToolEntry};
    #[test]
    fn hidden_tools_do_not_change_group_status() {
        let mut registry = ToolRegistry::default();
        for name in ["local_probe", "hidden_probe"] {
            let mut e = ToolEntry::new(name, "workspace", json!({}), Owner::Builtin, |_| {
                String::new()
            });
            e.check_fn = Some(std::sync::Arc::new(move || name == "hidden_probe"));
            registry.register(None, e, false).unwrap();
        }
        let enabled = Names::new();
        assert!(unavailable_toolsets(&mut registry, "s", &enabled, |_| true).is_empty());
        assert_eq!(
            unavailable_toolsets(&mut registry, "s", &enabled, |n| n == "local_probe"),
            [json!({"name":"workspace","tools":["local_probe"],"env_vars":[]})]
        );
    }
}
