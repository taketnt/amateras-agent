//! Combine process observations with installed units. No command lines or
//! environment values are copied into the report.
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

fn nix_managed(path: &str) -> bool {
    let path = Path::new(path);
    path.starts_with("/nix/store")
        || path
            .canonicalize()
            .is_ok_and(|p| p.starts_with("/nix/store"))
}

pub fn classify_running(item: &Value) -> &str {
    let nix = item["unit_path"].as_str().is_some_and(nix_managed);
    match item["supervisor"].as_str() {
        Some("systemd") if nix => return "nix-systemd",
        Some("launchd") if nix => return "nix-launchd",
        Some(s) if !s.is_empty() => return s,
        _ => {}
    }
    if item["desktop_ssh"] == true {
        return "desktop-ssh";
    }
    if item["desktop_local"] == true {
        return "desktop-local";
    }
    let group = item["cgroup"].as_str().unwrap_or("");
    if item["container"] == true
        || ["docker", "containerd", "libpod", "kubepods", "/lxc/"]
            .iter()
            .any(|&tag| group.contains(tag))
    {
        return "container";
    }
    match (item["os"].as_str(), item["ppid"].as_u64()) {
        (Some("win32"), _) | (_, None) | (Some("darwin"), Some(0 | 1)) => "unknown",
        (_, Some(0 | 1)) => "detached",
        _ => "manual",
    }
}

pub fn collect_backends(own_home: &Path, running: &[Value], installed: &[Value]) -> Vec<Value> {
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    for (live, rows) in [(true, running), (false, installed)] {
        for row in rows.iter().filter(|r| r.is_object()) {
            let kind = classify_running(row);
            if !live
                && !matches!(kind, "launchd" | "nix-launchd")
                && !matches!(
                    row["state"].as_str(),
                    Some(
                        "enabled"
                            | "enabled-runtime"
                            | "linked"
                            | "linked-runtime"
                            | "static"
                            | "generated"
                            | "alias"
                            | "indirect"
                    )
                )
            {
                continue;
            }
            if let Some(unit) = row["unit"].as_str() {
                let id = (kind.to_owned(), row["scope"].to_string(), unit.to_owned());
                if !seen.insert(id) && !live {
                    continue;
                }
            }
            let mut item = json!({"supervisor":kind,"running":live,
                "not_applied":"Report only: changes no service.","notes":[]});
            for key in [
                "pid",
                "start_time",
                "unit",
                "scope",
                "unit_path",
                "state",
                "home",
                "host",
                "port",
                "mode",
                "running_turns",
            ] {
                item[key] = row[key].clone();
            }
            if let Some(home) = row["home"].as_str() {
                let path = Path::new(home);
                item["this_home"] = json!(
                    path == own_home
                        || matches!(
                    (path.canonicalize(), own_home.canonicalize()), (Ok(a),Ok(b)) if a == b)
                );
            }
            if row["state"] == "disabled" {
                item["notes"] = json!(["Disabled at boot."]);
            }
            items.push(item);
        }
    }
    items
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        environment_variables ["EnvironmentVariables"],
        label ["Label"] || "",
        program_arguments ["ProgramArguments"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Props {
        environment ["Environment"] => "",
        unit_file_state ["UnitFileState"] || null,
    }
}

crate::native::inputs::assign! {
    Props {
        set_scope ["Scope"],
    }
}

crate::native::inputs::checks! {
    Props {
        has_fragment_path ["FragmentPath"] truthy,
    }
}

crate::native::inputs::normalized! {
    Data {
        label_strip ["Label"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_matching_installed_scope_and_drop_argv() {
        let row = json!({"supervisor":"systemd","state":"enabled","unit":"a","scope":"user",
            "home":"/local","argv":["-c","hidden"]});
        let mut other = row.clone();
        other["scope"] = json!("system");
        let items = collect_backends(Path::new("/local"), &[row.clone()], &[row, other]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["this_home"], true);
        assert_eq!(items[1]["running"], false);
        assert!(!items[0].to_string().contains("hidden"));
    }

    #[test]
    fn orphan_on_macos_is_ambiguous() {
        assert_eq!(
            classify_running(&json!({"os":"darwin","ppid":1})),
            "unknown"
        );
        assert_eq!(
            classify_running(&json!({"os":"linux","ppid":1})),
            "detached"
        );
    }
}
