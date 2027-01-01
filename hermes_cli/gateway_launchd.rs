//! macOS LaunchAgent definition and policy-controlled lifecycle.
use super::gateway_bundled_env::{launchd_bundled_env_xml, BUNDLED_RESOURCE_ENV_VARS};
use super::gateway_runtime_service::valid_profile;
use std::{collections::BTreeMap, path::Path};

pub fn get_launchd_label(suffix: &str) -> Option<String> {
    if suffix.is_empty() {
        return Some("com.taketnt.amateras.gateway".into());
    }
    valid_profile(suffix).then(|| format!("com.taketnt.amateras.gateway-{suffix}"))
}

pub fn probe_launchd_domain_for_label(
    uid: u32,
    gui_loaded: bool,
    user_loaded: bool,
    manager: &str,
) -> Option<String> {
    if gui_loaded && user_loaded {
        return None;
    }
    let kind = if gui_loaded || (!user_loaded && manager.contains("Aqua")) {
        "gui"
    } else {
        "user"
    };
    Some(format!("{kind}/{uid}"))
}

pub fn launchd_error_indicates_unloaded(code: i32) -> bool {
    matches!(code, 3 | 113 | 125)
}
pub fn launchctl_domain_unsupported(code: i32) -> bool {
    matches!(code, 5 | 125)
}
pub fn launchd_reload_budget(drain: f64) -> f64 {
    if drain.is_finite() {
        drain.max(30.0)
    } else {
        30.0
    }
}

pub fn launchctl_supervised_pid(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let (key, value) = line.trim().split_once('=')?;
        if !key.trim().trim_matches('"').eq_ignore_ascii_case("pid") {
            return None;
        }
        value
            .trim()
            .trim_end_matches(';')
            .parse::<u32>()
            .ok()
            .filter(|pid| *pid > 1)
    })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|c| c == "..")
}

pub struct Plist<'a> {
    pub suffix: &'a str,
    pub launcher: &'a str,
    pub home: &'a str,
    pub cwd: &'a str,
    pub priority_dirs: &'a [String],
    pub shell_dirs: &'a [String],
    pub resources: &'a BTreeMap<String, String>,
    pub nofile: Option<u64>,
}

pub fn launchd_program_arguments(spec: &Plist<'_>) -> Result<Vec<String>, &'static str> {
    if !absolute(spec.launcher) || !absolute(spec.home) {
        return Err("invalid launcher or home");
    }
    let home = Path::new(spec.home);
    let mut args = vec![spec.launcher.into()];
    if home.parent().is_some_and(|p| p.ends_with("profiles")) {
        let name = home
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid profile")?;
        if name != spec.suffix || !valid_profile(name) {
            return Err("profile mismatch");
        }
        args.extend(["--profile".into(), name.into()]);
    } else if spec.suffix.is_empty() {
        args.extend(["--profile".into(), "default".into()]);
    }
    args.extend([
        "gateway".into(),
        "run".into(),
        "--external-supervisor".into(),
    ]);
    Ok(args)
}

pub fn generate_launchd_plist(spec: &Plist<'_>) -> Result<String, &'static str> {
    let label = get_launchd_label(spec.suffix).ok_or("invalid service label")?;
    if !absolute(spec.cwd) {
        return Err("invalid working directory");
    }
    let args = launchd_program_arguments(spec)?
        .iter()
        .map(|arg| format!("<string>{}</string>", escape(arg)))
        .collect::<Vec<_>>()
        .join("\n        ");
    let node = format!("{}/tools/node-", spec.home.trim_end_matches('/'));
    let mut path = Vec::new();
    for dir in spec
        .priority_dirs
        .iter()
        .chain(spec.shell_dirs.iter().filter(|s| !s.starts_with(&node)))
    {
        if !absolute(dir) || dir.contains(':') {
            return Err("invalid PATH entry");
        }
        if !path.contains(dir) {
            path.push(dir.clone());
        }
    }
    if path.is_empty() {
        return Err("empty service PATH");
    }
    let mut resources = Vec::new();
    for (k, v) in spec.resources {
        if !BUNDLED_RESOURCE_ENV_VARS.contains(&k.as_str()) || !absolute(v) {
            return Err("invalid resource path");
        }
        resources.push((k.as_str(), v.clone()));
    }
    let bundled = launchd_bundled_env_xml(&resources);
    let limit = spec
        .nofile
        .filter(|n| *n > 0)
        .map(|n| {
            format!(
        "<key>SoftResourceLimits</key><dict><key>NumberOfFiles</key><integer>{n}</integer></dict>"
    )
        })
        .unwrap_or_default();
    let home = escape(spec.home.trim_end_matches('/'));
    let cwd = escape(spec.cwd);
    let path = escape(&path.join(":"));
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
    <key>Label</key><string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        {args}
    </array>
    <key>WorkingDirectory</key><string>{cwd}</string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>PATH</key><string>{path}</string>
        <key>AMATERAS_HOME</key><string>{home}</string>
        <key>AMATERAS_SUPERVISED_CHILD</key><string>1</string>{bundled}
    </dict>
    <key>LimitLoadToSessionType</key><array><string>Aqua</string><string>Background</string></array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
    <key>ThrottleInterval</key><integer>30</integer>
    <key>ExitTimeOut</key><integer>60</integer>
    {limit}
    <key>StandardOutPath</key><string>{home}/logs/gateway.log</string>
    <key>StandardErrorPath</key><string>{home}/logs/gateway.error.log</string>
</dict>
</plist>
"#
    ))
}

pub fn normalize_plist_path_for_comparison(text: &str, keep: usize, home: &str) -> String {
    let text = text.trim().replace("\r\n", "\n");
    let Some((head, rest)) = text.split_once("<key>PATH</key>") else {
        return text;
    };
    let Some(rest) = rest.trim_start().strip_prefix("<string>") else {
        return text;
    };
    let Some((path, tail)) = rest.split_once("</string>") else {
        return text;
    };
    let parts: Vec<_> = path.split(':').filter(|s| !s.is_empty()).collect();
    let node = escape(&format!("{}/tools/node-", home.trim_end_matches('/')));
    let mut n = keep.min(parts.len());
    while n < parts.len() && parts[n].starts_with(&node) {
        n += 1;
    }
    let mask = if n < parts.len() {
        ":__AMATERAS_SHELL_PATH__"
    } else {
        ""
    };
    format!(
        "{head}<key>PATH</key><string>{}{mask}</string>{tail}",
        parts[..n].join(":")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Uninstall,
    Bootstrap,
    Bootout,
    Kickstart,
    Restart,
}

pub trait LaunchControl {
    fn now(&self) -> f64;
    fn wait(&self, seconds: f64) -> bool;
    /// Check the current service owner, domain, label and permitted operation on every call.
    fn authorize(&self, action: Action, target: &str) -> bool;
    fn invoke(&self, action: Action, target: &str, timeout: f64) -> i32;
    fn verified_pid(&self, target: &str) -> Option<u32>;
}

pub fn apply(
    host: &impl LaunchControl,
    action: Action,
    target: &str,
    deadline: f64,
) -> Result<(), &'static str> {
    let call = |op| {
        let left = deadline - host.now();
        if !left.is_finite() || left <= 0.0 {
            return Err("deadline elapsed");
        }
        if !host.authorize(op, target) {
            return Err("operation not approved");
        }
        Ok(host.invoke(
            op,
            target,
            left.min(if op == Action::Restart { 90.0 } else { 30.0 }),
        ))
    };
    let mut code = call(action)?;
    if action == Action::Bootstrap && code == 5 {
        let prior = call(Action::Bootout)?;
        if prior != 0 && !launchd_error_indicates_unloaded(prior) {
            return Err("bootout failed");
        }
        code = call(action)?;
    }
    if code == 0 || (action == Action::Bootout && launchd_error_indicates_unloaded(code)) {
        Ok(())
    } else if launchctl_domain_unsupported(code) {
        Err("unsupported launchd domain")
    } else {
        Err("launchd operation failed")
    }
}

pub fn wait_for_launchd_service_pid(
    host: &impl LaunchControl,
    target: &str,
    old: Option<u32>,
    deadline: f64,
) -> Option<u32> {
    loop {
        if let Some(pid) = host
            .verified_pid(target)
            .filter(|p| *p > 1 && Some(*p) != old)
        {
            return Some(pid);
        }
        let before = host.now();
        let left = deadline - before;
        if !left.is_finite() || left <= 0.0 || !host.wait(left.min(0.5)) || host.now() <= before {
            return None;
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PATH", InputType::Text, None)]
};

pub const LAUNCHD_SUPERVISION_VERIFY_TIMEOUT: f64 = 20.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguish_domains_and_parse_supervised_pid() {
        assert_eq!(
            probe_launchd_domain_for_label(501, false, true, "Aqua").as_deref(),
            Some("user/501")
        );
        assert!(probe_launchd_domain_for_label(501, true, true, "").is_none());
        assert_eq!(launchctl_supervised_pid("\"PID\" = 90;"), Some(90));
    }

    #[test]
    fn escape_plist_and_only_mask_inherited_path() {
        let spec = Plist {
            suffix: "",
            launcher: "/bin/amateras",
            home: "/home/a&b",
            cwd: "/tmp",
            priority_dirs: &["/bin".into()],
            shell_dirs: &["/usr/bin".into()],
            resources: &BTreeMap::new(),
            nofile: Some(4096),
        };
        let xml = generate_launchd_plist(&spec).unwrap();
        assert!(xml.contains("/home/a&amp;b/logs/gateway.log"));
        let norm = |s: &str| normalize_plist_path_for_comparison(s, 1, spec.home);
        assert_eq!(norm(&xml), norm(&xml.replace("/usr/bin", "/opt/bin")));
        assert_ne!(
            norm(&xml),
            norm(&xml.replace("/usr/bin", "/home/a&amp;b/tools/node-20"))
        );
    }
}
