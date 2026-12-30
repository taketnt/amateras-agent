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
    for entry in registry.ordered_entries(session) {
        if (!enabled.is_empty() && !enabled.contains(&entry.toolset)) || !visible(&entry.name) {
            continue;
        }
        groups
            .entry(entry.toolset.clone())
            .or_insert_with(|| (entry.requires_env.clone(), Vec::new()))
            .1
            .push(entry.name.clone());
    }
    groups
        .into_iter()
        .filter_map(|(name, (env, tools))| {
            // Several tools may share one probe. Once it fails, testing the
            // same probe again in this group cannot expose another tool.
            let mut checked = Vec::new();
            if tools.iter().any(|tool| {
                if let Some(probe) = registry
                    .get_entry(tool, session)
                    .and_then(|e| e.check_fn.as_ref())
                {
                    if checked.iter().any(|p| std::sync::Arc::ptr_eq(p, probe)) {
                        return false;
                    }
                    checked.push(probe.clone());
                }
                registry.available(tool, session)
            }) {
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

#[cfg(test)]
mod tool_path_tests {
    use super::*;
    #[test]
    fn registration_order_and_overlay() {
        use crate::tools::registry::{Owner, ToolEntry};
        let mut r = ToolRegistry::default();
        for (name, session, env) in [
            ("z", None, "FIRST"),
            ("a", None, "SECOND"),
            ("b", Some("s"), "LOCAL"),
            ("z", Some("s"), "SHADOW"),
        ] {
            let mut entry =
                ToolEntry::new(name, "group", json!({}), Owner::Builtin, |_| String::new());
            entry.check_fn = Some(std::sync::Arc::new(|| false));
            entry.requires_env.insert(env.into());
            r.register(session, entry, true).unwrap();
        }
        for (session, env, tools) in [
            ("s", "SHADOW", vec!["z", "a", "b"]),
            ("other", "FIRST", vec!["z", "a"]),
        ] {
            assert_eq!(
                unavailable_toolsets(&mut r, session, &Names::new(), |_| true),
                [json!({"name":"group","tools":tools,"env_vars":[env]})]
            );
        }
    }
    #[test]
    fn probes_once_per_group() {
        use crate::tools::registry::{Owner, Probe, ToolEntry};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let probe: Probe = Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            false
        });
        let mut r = ToolRegistry::default();
        for (name, set) in [("one", "alpha"), ("two", "alpha"), ("three", "beta")] {
            let mut entry = ToolEntry::new(name, set, json!({}), Owner::Builtin, |_| String::new());
            entry.check_fn = Some(probe.clone());
            entry.cache_probe = false;
            entry.requires_env.insert("LOCAL".into());
            r.register(None, entry, false).unwrap();
        }
        let missing = unavailable_toolsets(&mut r, "s", &Names::from(["alpha".into()]), |_| true);
        assert_eq!(
            missing,
            [json!({"name":"alpha","env_vars":["LOCAL"],"tools":["one","two"]})]
        );
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert_eq!(
            unavailable_toolsets(&mut r, "s", &Names::new(), |_| true).len(),
            2
        );
        assert_eq!(hits.load(Ordering::Relaxed), 3);
    }
}
