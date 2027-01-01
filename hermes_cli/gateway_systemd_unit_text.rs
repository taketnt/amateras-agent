//! systemd unit rendering and conservative account inspection. No process execution.
use super::gateway_bundled_env::{systemd_env_line, BUNDLED_RESOURCE_ENV_VARS};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemIdentity {
    pub username: String,
    pub group: String,
    pub home: String,
    pub uid: u32,
}

pub struct UnitText<'a> {
    pub description: &'a str,
    pub identity: Option<&'a SystemIdentity>,
    pub watchdog_seconds: u32,
    pub exec_start: &'a [String],
    pub working_dir: &'a str,
    pub extra_env: &'a BTreeMap<String, String>,
    pub path: &'a str,
    pub amateras_home: &'a str,
    pub bundled_env: &'a BTreeMap<String, String>,
    pub restart_code: u8,
    pub fatal_code: u8,
    pub exec_stop: &'a [String],
    pub exec_stop_post: &'a [String],
    pub timeout_stop: u32,
}

fn clean(s: &str) -> bool {
    !s.chars().any(char::is_control)
}
fn account(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}

fn command(argv: &[String]) -> Result<String, &'static str> {
    if !argv.first().is_some_and(|p| Path::new(p).is_absolute())
        || argv.iter().any(|s| !clean(s) || s.contains(';'))
    {
        return Err("invalid service command");
    }
    Ok(argv
        .iter()
        .map(|s| {
            let escaped = s
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('%', "%%")
                .replace('$', "$$");
            format!("\"{escaped}\"")
        })
        .collect::<Vec<_>>()
        .join(" "))
}

pub fn render_systemd_unit(u: &UnitText<'_>) -> Result<String, &'static str> {
    if [u.description, u.working_dir, u.path, u.amateras_home]
        .into_iter()
        .any(|v| !clean(v) || v.ends_with('\\'))
        || !Path::new(u.working_dir).is_absolute()
        || !Path::new(u.amateras_home).is_absolute()
        || u.path.split(':').any(|p| !Path::new(p).is_absolute())
        || u.fatal_code == u.restart_code
    {
        return Err("invalid service settings");
    }
    let mut ordering = String::new();
    let mut identity = String::new();
    let mut env = String::new();
    let mut target = "default.target";
    if let Some(id) = u.identity {
        if !account(&id.username)
            || !account(&id.group)
            || !clean(&id.home)
            || !Path::new(&id.home).is_absolute()
        {
            return Err("invalid service identity");
        }
        ordering = format!("After=user@{0}.service\nWants=user@{0}.service\n", id.uid);
        identity = format!("User={}\nGroup={}\n", id.username, id.group);
        env += &systemd_env_line("HOME", &id.home);
        env += &systemd_env_line("USER", &id.username);
        env += &systemd_env_line("LOGNAME", &id.username);
        target = "multi-user.target";
    }
    for (k, v) in u.extra_env {
        if !matches!(k.as_str(), "LANG" | "LC_ALL" | "TZ" | "XDG_RUNTIME_DIR") || !clean(v) {
            return Err("unsupported environment entry");
        }
        env += &systemd_env_line(k, v);
    }
    env += &systemd_env_line("PATH", u.path);
    env += "\n";
    env += &systemd_env_line("AMATERAS_HOME", u.amateras_home);
    env += &systemd_env_line("AMATERAS_SUPERVISED_CHILD", "1");
    for (k, v) in u.bundled_env {
        if !BUNDLED_RESOURCE_ENV_VARS.contains(&k.as_str())
            || !clean(v)
            || !Path::new(v).is_absolute()
        {
            return Err("invalid resource path");
        }
        env += &systemd_env_line(k, v);
    }
    let kind = if u.watchdog_seconds == 0 {
        "simple".into()
    } else {
        format!(
            "notify\nNotifyAccess=main\nWatchdogSec={}s",
            u.watchdog_seconds
        )
    };
    let desc = u.description.replace('%', "%%");
    let cwd = u.working_dir.replace('%', "%%");
    let start = command(u.exec_start)?;
    let stop = command(u.exec_stop)?;
    let post = command(u.exec_stop_post)?;
    let (restart, fatal, timeout) = (u.restart_code, u.fatal_code, u.timeout_stop);
    Ok(format!(
        "[Unit]
Description={desc}
After=network-online.target
Wants=network-online.target
{ordering}StartLimitIntervalSec=0

[Service]
Type={kind}
{identity}ExecStart={start}
WorkingDirectory={cwd}
{env}Restart=always
RestartSec=5
RestartForceExitStatus={restart}
SuccessExitStatus={restart}
RestartPreventExitStatus={fatal}
KillMode=mixed
KillSignal=SIGTERM
ExecReload=/bin/kill -USR1 $MAINPID
ExecStop=-{stop}
ExecStopPost=-{post}
TimeoutStopSec={timeout}
StandardOutput=journal
StandardError=journal

[Install]
WantedBy={target}
"
    ))
}

pub const GENERATED_SERVICE_KEYS: &[&str] = &[
    "Type",
    "NotifyAccess",
    "WatchdogSec",
    "User",
    "Group",
    "ExecStart",
    "WorkingDirectory",
    "Environment",
    "Restart",
    "RestartSec",
    "RestartForceExitStatus",
    "SuccessExitStatus",
    "RestartPreventExitStatus",
    "KillMode",
    "KillSignal",
    "ExecReload",
    "ExecStop",
    "ExecStopPost",
    "TimeoutStopSec",
    "StandardOutput",
    "StandardError",
    "RestartMaxDelaySec",
    "RestartSteps",
];

fn unit_lines(text: &str) -> Vec<(String, bool)> {
    let mut result = Vec::new();
    let mut pending = String::new();
    let mut marked = false;
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.starts_with(['#', ';']) {
            continue;
        }
        marked |= line.ends_with('\\');
        if !pending.is_empty() {
            pending.push(' ');
        }
        pending.push_str(line);
        if (raw.len() - raw.trim_end_matches('\\').len()) % 2 == 1 {
            pending.pop();
            continue;
        }
        result.push((pending.trim().to_string(), marked));
        pending.clear();
        marked = false;
    }
    if marked {
        result.push((pending, true));
    }
    result
}

pub fn unit_service_user(text: &str) -> (bool, Option<String>) {
    let (mut service, mut continued, mut foreign) = (false, false, false);
    let mut user = None;
    let mut flags = BTreeMap::new();
    for (line, marked) in unit_lines(text) {
        if line.starts_with('[') {
            service = line == "[Service]";
            continue;
        }
        if !service || line.is_empty() {
            continue;
        }
        continued |= marked;
        let Some((key, value)) = line.split_once('=') else {
            return (false, None);
        };
        let (key, value) = (key.trim(), value.trim());
        let id = key.replace([' ', '\t'], "").to_ascii_lowercase();
        if (id == "user" && (key != "User" || marked || (!value.is_empty() && !account(value))))
            || (id == "dynamicuser" && (key != "DynamicUser" || marked))
        {
            let who = value.trim_matches(['\'', '"']);
            return (
                false,
                (id == "user" && !who.is_empty()).then(|| who.to_owned()),
            );
        }
        match key {
            "User" => user = (!value.is_empty()).then(|| value.to_owned()),
            "DynamicUser" | "PrivateUsers" => {
                flags.insert(
                    key.to_string(),
                    matches!(
                        value.to_ascii_lowercase().as_str(),
                        "0" | "no" | "false" | "off"
                    ),
                );
            }
            _ => foreign |= !GENERATED_SERVICE_KEYS.contains(&key),
        }
    }
    if flags.get("DynamicUser") == Some(&false)
        || (user.is_none() && (continued || foreign || flags.values().any(|ok| !*ok)))
    {
        return (false, None);
    }
    (true, user)
}

pub fn installed_unit_account(text: &str) -> Option<String> {
    let (ok, user) = unit_service_user(text);
    ok.then(|| user.unwrap_or_else(|| "root".into()))
}

pub fn resolved_unit_account(
    text: &str,
    resolve: impl FnOnce(&str) -> Option<SystemIdentity>,
) -> Option<(String, u32)> {
    let name = installed_unit_account(text)?;
    let id = resolve(&name)?;
    (!id.group.is_empty() && (id.username == name || id.uid.to_string() == name))
        .then_some((name, id.uid))
}

pub fn repair_command(
    unit: &Path,
    system_unit: &Path,
    home: &Path,
    args: &[String],
) -> Option<Vec<String>> {
    if unit != system_unit || !unit.is_absolute() || !home.is_absolute() {
        return None;
    }
    let mut argv = vec!["sudo".to_owned()];
    if unit.file_name()? != "amateras-gateway.service" {
        argv.extend(["env".into(), format!("AMATERAS_HOME={}", home.to_str()?)]);
    }
    argv.extend(["amateras".to_string(), "gateway".to_string()]);
    argv.extend_from_slice(args);
    Some(argv)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SystemIdentity {
        username,
        group,
        home,
        uid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Values {
        dynamic_user ["DynamicUser"] => "no",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_implicit_root_for_unknown_directives() {
        assert_eq!(installed_unit_account("[Service]\nExtra=yes"), None);
        assert_eq!(
            installed_unit_account("[Service]\nDynamicUser=yes\nUser=alice"),
            None
        );
        assert_eq!(installed_unit_account("[Service]\nUser=al\\\nice"), None);
        assert_eq!(
            installed_unit_account("[Service]\nPrivateUsers=false"),
            Some("root".into())
        );
    }

    #[test]
    fn render_and_parse_identity() {
        let identity = SystemIdentity {
            username: "svc".into(),
            group: "users".into(),
            home: "/home/svc".into(),
            uid: 500,
        };
        let argv = vec!["/bin/amateras".into(), "gateway".into(), "run".into()];
        let empty = BTreeMap::new();
        let mut unit = UnitText {
            description: "Amateras",
            identity: Some(&identity),
            watchdog_seconds: 20,
            exec_start: &argv,
            working_dir: "/srv",
            extra_env: &empty,
            path: "/usr/bin:/bin",
            amateras_home: "/srv/app",
            bundled_env: &empty,
            restart_code: 75,
            fatal_code: 78,
            exec_stop: &argv,
            exec_stop_post: &argv,
            timeout_stop: 60,
        };
        let text = render_systemd_unit(&unit).unwrap();
        assert_eq!(installed_unit_account(&text), Some("svc".into()));
        assert!(text.contains("WatchdogSec=20s"));
        unit.description = "bad\nUser=root";
        assert!(render_systemd_unit(&unit).is_err());
    }
}
