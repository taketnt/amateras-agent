//! Exact profile and checkout ownership from host-provided process observations.
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub type Scope = BTreeSet<PathBuf>;

pub fn update_scope_homes(invoking: Option<&Path>, inventory: &[PathBuf]) -> Scope {
    let mut homes: Scope = inventory
        .iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    if let Some(home) = invoking {
        let Ok(home) = home.canonicalize() else {
            return Scope::new();
        };
        if !homes.contains(&home) && homes.iter().any(|p| home.starts_with(p)) {
            return Scope::from([home]);
        }
        homes.insert(home);
    }
    homes
}

pub fn home_in_update_scope(home: &Path, scope: &Scope) -> bool {
    home.is_absolute() && home.canonicalize().is_ok_and(|path| scope.contains(&path))
}

pub fn gateway_pid_home(
    pid: u32,
    live_home: Option<&Path>,
    started: Option<f64>,
    ledger: &[Value],
) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    if let Some(home) = live_home {
        return home.is_absolute().then(|| home.to_owned());
    }
    let born = started.filter(|s| s.is_finite() && *s > 0.)?;
    let row = ledger.iter().find(|v| {
        v["pid"].as_u64() == Some(pid.into())
            && v["purpose"] == "gateway"
            && v["create_time"].as_f64() == Some(born)
    })?;
    let home = PathBuf::from(row["amateras_home"].as_str()?);
    home.is_absolute().then_some(home)
}

pub type PidPartition = (Vec<u32>, Vec<(u32, Option<PathBuf>)>);

pub fn partition_gateway_pids_by_scope(
    pids: &[u32],
    scope: &Scope,
    home: impl Fn(u32) -> Option<PathBuf>,
) -> PidPartition {
    let mut owned = Vec::new();
    let mut skipped = Vec::new();
    for pid in pids {
        let path = home(*pid);
        if *pid > 0
            && path
                .as_deref()
                .is_some_and(|p| home_in_update_scope(p, scope))
        {
            owned.push(*pid);
        } else {
            skipped.push((*pid, path));
        }
    }
    (owned, skipped)
}

fn words(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut value = String::new();
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if c == '\\' && quote != Some('\'') {
            value.push(chars.next()?);
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c.is_whitespace() && quote.is_none() {
            if !value.is_empty() {
                out.push(std::mem::take(&mut value));
            }
        } else {
            value.push(c);
        }
    }
    if quote.is_some() {
        return None;
    }
    if !value.is_empty() {
        out.push(value);
    }
    Some(out)
}

pub fn systemd_unit_home(
    live: Option<&Path>,
    environment: Option<&str>,
    user_home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(home) = live {
        return Some(home.to_owned());
    }
    for item in words(environment?)? {
        if let Some(value) = item.strip_prefix("AMATERAS_HOME=") {
            return (!value.trim().is_empty()).then(|| PathBuf::from(value.trim()));
        }
    }
    user_home.map(|p| p.join(".amateras"))
}

pub fn systemd_exec_start_argv(text: &str) -> Vec<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
        .and_then(|line| words(line.trim_start_matches(['-', '@', ':', '+', '!'])))
        .unwrap_or_default()
}

pub fn foreign_checkout(
    ours: &Path,
    argv: &[String],
    interpreter: &[String],
    resolve_root: impl Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let mut roots = Scope::new();
    let skip = usize::from(argv.first().is_some_and(|arg| {
        Path::new(arg)
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("python"))
    }));
    for raw in argv.iter().skip(skip) {
        roots.extend(resolve_root(raw));
        for embedded in raw.split(['\'', '"']).skip(1).step_by(2) {
            roots.extend(resolve_root(embedded));
        }
    }
    if roots.is_empty() {
        for arg in argv.iter().take(skip).chain(interpreter) {
            roots.extend(resolve_root(arg));
        }
    }
    if roots.contains(ours) {
        None
    } else {
        roots.into_iter().next()
    }
}

pub fn describe_skipped_runtime(
    kind: &str,
    name: &str,
    home: Option<&Path>,
    checkout: Option<&Path>,
) -> String {
    let detail = match (checkout, home) {
        (Some(path), _) => format!("another checkout ({})", path.display()),
        (_, Some(path)) => format!("another home ({})", path.display()),
        _ => "ownership could not be verified".into(),
    };
    format!("Skipping {kind} {name}: {detail}")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        pid,
        purpose,
    }
    Record {
        argv || [],
        pid,
    }
}

crate::native::inputs::required! {
    Data {
        environment_variables ["EnvironmentVariables"],
    }
}

crate::native::inputs::checks! {
    Entry {
        purpose_is_gateway ["purpose"] eq => "gateway",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stale_pid_cannot_prove_ownership() {
        let ledger = [json!({"pid":42,"purpose":"gateway","create_time":1,"amateras_home":"/a"})];
        assert!(gateway_pid_home(42, None, Some(2.), &ledger).is_none());
        assert!(gateway_pid_home(42, None, None, &ledger).is_none());
        assert_eq!(
            partition_gateway_pids_by_scope(&[42], &Scope::new(), |_| None)
                .1
                .len(),
            1
        );
    }

    #[test]
    fn unit_quoted_home_and_command() {
        assert_eq!(
            systemd_unit_home(None, Some("X=a \"AMATERAS_HOME=/a b\""), None),
            Some(PathBuf::from("/a b"))
        );
        assert_eq!(
            systemd_exec_start_argv("ExecStart=-\"/a b\" gateway"),
            ["/a b", "gateway"]
        );
        assert!(systemd_exec_start_argv("ExecStart='broken").is_empty());
    }
}
