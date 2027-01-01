//! Best-effort notices for profile-owned legacy dashboard and serve processes.
use super::backend_migration_marker::backend_retired_by_migration;
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, sync::mpsc, time::Duration};

pub const PLAN_ARGS: &str = "gateway migrate --backends";
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(5);

fn field<'a>(item: &'a Value, name: &str) -> &'a str {
    item[name].as_str().unwrap_or_default()
}

fn serves_this_home(
    item: &Value,
    is_default: bool,
    unit_owner: &impl Fn(&Value) -> Option<bool>,
) -> bool {
    let running = item["running"] == true;
    let scope = field(item, "scope");
    let own = item["this_home"].as_bool();
    if !running
        && !field(item, "unit").is_empty()
        && !scope.is_empty()
        && matches!(field(item, "supervisor"), "systemd" | "nix-systemd")
    {
        return (scope == "user" || own == Some(true)) && unit_owner(item) == Some(true);
    }
    own.unwrap_or(!running && scope == "user" && is_default)
}

pub fn backends_serving_home(
    items: &[Value],
    is_default: bool,
    retired: bool,
    unit_owner: impl Fn(&Value) -> Option<bool>,
) -> Vec<&Value> {
    items
        .iter()
        .filter(|item| {
            !matches!(field(item, "supervisor"), "desktop-ssh" | "desktop-local")
                && (!retired || item["running"] == true)
                && serves_this_home(item, is_default, &unit_owner)
        })
        .collect()
}

fn safe_label(s: &str) -> &str {
    if s.is_empty()
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
    {
        "unknown"
    } else {
        s
    }
}

pub fn describe(item: &Value) -> String {
    let args: Vec<_> = item["argv"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let kind = args
        .iter()
        .copied()
        .find(|s| matches!(*s, "serve" | "dashboard"))
        .unwrap_or("dashboard / amateras serve");
    let port = args.iter().enumerate().find_map(|(idx, arg)| {
        let value = if *arg == "--port" {
            *args.get(idx + 1)?
        } else {
            arg.strip_prefix("--port=")?
        };
        value.parse::<u16>().ok()
    });
    let supervisor = safe_label(field(item, "supervisor"));
    let unit = field(item, "unit");
    let mut labels = Vec::new();
    if !unit.is_empty() {
        let scope = safe_label(field(item, "scope"));
        labels.push(format!("{supervisor} {scope} unit {}", safe_label(unit)));
    } else {
        labels.push(
            match supervisor {
                "manual" => "started by hand",
                "detached" => "running detached",
                _ => supervisor,
            }
            .to_owned(),
        );
    }
    labels.push(
        item["pid"]
            .as_u64()
            .filter(|pid| *pid > 0)
            .map(|pid| format!("PID {pid}"))
            .unwrap_or_else(|| "installed, not running".into()),
    );
    if let Some(port) = port {
        labels.push(format!("port {port}"));
    }
    format!("amateras {kind} ({})", labels.join(", "))
}

pub fn plan_command(home: &Path, powershell: bool) -> Option<String> {
    let path = home.to_str()?;
    if !home.is_absolute() || path.chars().any(char::is_control) {
        return None;
    }
    Some(if powershell {
        format!(
            "$env:AMATERAS_HOME='{}'; amateras {PLAN_ARGS}",
            path.replace('\'', "''")
        )
    } else {
        format!(
            "AMATERAS_HOME='{}' amateras {PLAN_ARGS}",
            path.replace('\'', "'\\''")
        )
    })
}

pub fn old_backend_notice(
    home: &Path,
    is_default: bool,
    runs_elsewhere: bool,
    items: &[Value],
    config: Option<&Value>,
    unit_owner: impl Fn(&Value) -> Option<bool>,
) -> Option<String> {
    if runs_elsewhere {
        return None;
    }
    let rows = backends_serving_home(
        items,
        is_default,
        backend_retired_by_migration(Some(home)),
        unit_owner,
    );
    if rows.is_empty() {
        return None;
    }
    let relay = config.is_some_and(|cfg| {
        let mode = &cfg["dashboard"]["sessions"];
        mode.is_null()
            || mode
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("gateway"))
    });
    let note = if relay {
        "Chats already run in the gateway."
    } else {
        "These backends may run chats separately from the gateway."
    };
    let names = rows
        .into_iter()
        .map(describe)
        .collect::<Vec<_>>()
        .join(", ");
    let plan = plan_command(home, cfg!(windows))?;
    Some(format!("Legacy Amateras backend detected for this profile. {names}. {note} Preview the migration with {plan}"))
}

pub fn update_saw_old_backend(plan: &Value, restart: &Value, active: &str) -> bool {
    let siblings: BTreeSet<_> = plan["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| active != "custom" && *name != active)
        .collect();
    if plan["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|runtime| {
            matches!(field(runtime, "kind"), "serve" | "dashboard")
                && !matches!(field(runtime, "supervisor"), "desktop" | "desktop-ssh")
                && !siblings.contains(field(runtime, "profile"))
        })
    {
        return true;
    }
    ["restarted_services", "failed_or_stale_units"]
        .into_iter()
        .any(|key| {
            restart[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|path| {
                    let name = path.rsplit('/').next().unwrap_or_default();
                    let unit = name.strip_suffix(".service").unwrap_or(name);
                    ["amateras-serve", "amateras-dashboard"]
                        .into_iter()
                        .any(|prefix| {
                            if unit == prefix {
                                return !siblings.contains("default");
                            }
                            unit.strip_prefix(prefix)
                                .and_then(|s| s.strip_prefix('-'))
                                .is_some_and(|profile| {
                                    !profile.is_empty() && !siblings.contains(profile)
                                })
                        })
                })
        })
}

/// Only supply a read-only local inventory scan. Its failure cannot undo an update.
pub fn print_old_backend_notice(
    plan: &Value,
    restart: &Value,
    active: &str,
    timeout: Duration,
    scan: impl FnOnce() -> Option<String> + Send + 'static,
    print: impl FnOnce(&str),
) {
    if !update_saw_old_backend(plan, restart, active) {
        return;
    }
    let (send, receive) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("update-old-backend-notice".into())
        .spawn(move || {
            let _ = send.send(scan());
        })
        .is_err()
    {
        return;
    }
    if let Ok(Some(notice)) = receive.recv_timeout(timeout) {
        print(&notice);
    }
}

pub const SCAN_TIMEOUT_SECONDS: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_profile_exclusion() {
        let plan = json!({"profiles":["work","workbench"]});
        let restart = json!({"restarted_services":["user/amateras-serve-workbench.service"]});
        assert!(!update_saw_old_backend(&plan, &restart, "work"));
        assert!(update_saw_old_backend(&plan, &restart, "workbench"));
        assert!(update_saw_old_backend(&plan, &restart, "custom"));
    }

    #[test]
    fn retired_only_reports_live_owned_backend() {
        let rows = [
            json!({"supervisor":"desktop-local","running":true,"this_home":true}),
            json!({"scope":"user","running":false}),
            json!({"this_home":true,"running":true,"argv":["serve","--port=3000","--token=private"]}),
        ];
        let kept = backends_serving_home(&rows, true, true, |_| None);
        assert_eq!(kept.len(), 1);
        assert!(describe(kept[0]).contains("3000"));
        assert!(!describe(kept[0]).contains("private"));
    }
}
