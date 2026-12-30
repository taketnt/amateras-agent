//! Decide which home owns a named profile when its gateway is offline.
use crate::gateway::status::read_json_file;
use crate::utils::booleans::parse_bool;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub trait ProfilePolicy {
    fn default_root(&self) -> &Path;
    fn config(&self, home: &Path) -> Value;
    fn multiplex_override(&self) -> Option<bool> {
        None
    }
    fn status(&self, root: &Path) -> Option<Value> {
        read_json_file(&root.join("gateway_state.json"), false)
    }
}

fn clean(home: &Path) -> PathBuf {
    let mut path = PathBuf::new();
    for component in home.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if path.file_name().is_some() => {
                path.pop();
            }
            Component::ParentDir if path.has_root() => {}
            _ => path.push(component),
        }
    }
    path
}

pub fn multiplexer_root_for(home: &Path, default: &Path) -> Option<PathBuf> {
    let path = clean(home);
    for candidate in path.ancestors() {
        let name = candidate.file_name()?;
        if name == ".amateras" {
            break;
        }
        let profiles = candidate.parent()?;
        if !profiles.ends_with("profiles") || name.to_string_lossy().starts_with('.') {
            continue;
        }
        let root = profiles.parent()?;
        let marked = root.ends_with(".amateras")
            || root == default
            || ["config.yaml", ".env", "state.db"]
                .iter()
                .any(|marker| root.join(marker).exists())
            || profiles.join(".deleted").is_dir()
            || root
                .canonicalize()
                .is_ok_and(|path| default.canonicalize().is_ok_and(|other| path == other));
        if marked {
            return Some(root.to_owned());
        }
    }
    None
}

pub fn host_serves_named_profile(
    root: &Path,
    home: &Path,
    policy: &dyn ProfilePolicy,
) -> Option<bool> {
    use super::gateway_multiplex_mode::{
        explicit_multiplex_flag, host_serves_named_profile as decision,
    };
    if parse_bool(&policy.config(home)["gateway"]["standalone"], false) {
        return decision(true, None);
    }
    let explicit = policy
        .multiplex_override()
        .or_else(|| explicit_multiplex_flag(&policy.config(root), None));
    decision(false, explicit)
}

pub fn implied_host_root(home: &Path, policy: &dyn ProfilePolicy) -> Option<PathBuf> {
    let root = multiplexer_root_for(home, policy.default_root())?;
    (host_serves_named_profile(&root, home, policy) != Some(false)).then_some(root)
}

pub fn multiplexer_serves_home(home: &Path, policy: &dyn ProfilePolicy) -> Option<PathBuf> {
    let home = clean(home);
    let root = multiplexer_root_for(&home, policy.default_root())?;
    if let Some(serves) = host_serves_named_profile(&root, &home, policy) {
        return serves.then_some(root);
    }
    let status = policy.status(&root)?;
    let name = home.file_name()?.to_str()?.trim().to_lowercase();
    let listed = status["served_profiles"]
        .as_array()?
        .iter()
        .filter(|v| crate::native::json_truthy(v))
        .filter_map(super::gateway_multiplex_served::recorded_name)
        .any(|s| s.trim().to_lowercase() == name);
    listed.then_some(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Policy(bool, bool, Value);

    impl ProfilePolicy for Policy {
        fn default_root(&self) -> &Path {
            Path::new("root")
        }

        fn config(&self, home: &Path) -> Value {
            if home == self.default_root() {
                json!({"multiplex_profiles":self.0})
            } else {
                json!({"gateway":{"standalone":self.1}})
            }
        }

        fn status(&self, _: &Path) -> Option<Value> {
            Some(json!({"served_profiles":self.2}))
        }
    }

    #[test]
    fn standalone_precedes_host_and_retired_false_uses_snapshot() {
        let numbered = Policy(false, false, json!([42]));
        assert_eq!(
            multiplexer_serves_home(Path::new("root/profiles/42"), &numbered),
            Some(PathBuf::from("root"))
        );
        let home = Path::new("root/profiles/Test");
        let root = Some(PathBuf::from("root"));
        let mut p = Policy(true, true, json!(["test"]));
        assert_eq!(multiplexer_serves_home(home, &p), None);
        assert_eq!(implied_host_root(home, &p), None);
        p.1 = false;
        p.0 = false;
        assert_eq!(multiplexer_serves_home(home, &p), root);
        p.2 = Value::Null;
        assert_eq!(multiplexer_serves_home(home, &p), None);
        assert_eq!(implied_host_root(home, &p), root);
        p.0 = true;
        assert_eq!(multiplexer_serves_home(home, &p), root);
        assert_eq!(
            multiplexer_serves_home(Path::new("root/profiles/.deleted"), &p),
            None
        );
    }
}
