//! Read-only host projections. The owner supplies snapshots, never process handles.
use serde_json::Value;
use std::collections::BTreeMap;

pub const DETACHED_UNIT_PREFIX: &str = "amateras-backend-migration-";
pub const HEALTH_TIMEOUT: u64 = 3;

pub fn parse_show(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn words(input: &str) -> Result<Vec<String>, &'static str> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;
    for c in input.chars() {
        if escaped {
            current.push(c);
            escaped = false;
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '"' | '\'') {
            quote = Some(c);
            started = true;
        } else if quote.is_none() && c.is_whitespace() {
            if started || !current.is_empty() {
                result.push(std::mem::take(&mut current));
                started = false;
            }
        } else {
            current.push(c);
        }
    }
    if escaped || quote.is_some() {
        return Err("unreadable unit arguments");
    }
    if started || !current.is_empty() {
        result.push(current);
    }
    Ok(result)
}

pub fn exec_start_argv(value: &str) -> Vec<String> {
    let Some((_, tail)) = value.split_once("argv[]=") else {
        return vec![];
    };
    words(tail.split(" ;").next().unwrap_or("")).unwrap_or_default()
}

/// Retain names only. Service variables must be provisioned separately.
pub fn unit_environment_names(text: &str) -> Result<Vec<String>, &'static str> {
    let mut names = Vec::new();
    for line in text.lines().filter_map(|s| s.strip_prefix("Environment=")) {
        if line.trim().is_empty() {
            names.clear();
        }
        for word in words(line)? {
            if word.replace("%%", "").contains('%') {
                return Err("unresolved service specifier");
            }
            if let Some((name, _)) = word.split_once('=') {
                if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return Err("invalid unit environment key");
                }
                if !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    Ok(names)
}

pub fn backend_runtime(argv: &[String]) -> Option<(String, String, u16)> {
    let mut words = argv.iter().map(String::as_str).peekable();
    let first = words.next()?.rsplit(['/', '\\']).next()?;
    if !matches!(first, "amateras" | "amateras.exe" | "serve" | "dashboard") {
        return None;
    }
    let mode = if matches!(first, "serve" | "dashboard") {
        first
    } else {
        if matches!(words.peek(), Some(&"-p" | &"--profile")) {
            words.next();
            words.next()?;
        }
        words.next()?
    };
    if !matches!(mode, "dashboard" | "serve") {
        return None;
    }
    let mut host = "127.0.0.1";
    let mut port: u16 = 9119;
    while let Some(word) = words.next() {
        let (key, inline) = word
            .split_once('=')
            .map_or((word, None), |(k, v)| (k, Some(v)));
        match key {
            "--host" => host = inline.or_else(|| words.next())?,
            "--port" => port = inline.or_else(|| words.next())?.parse().ok()?,
            "--status" | "--stop" | "--help" | "-h" | "register" | "password" => return None,
            "--no-open" | "--insecure" => {}
            _ => return None,
        }
    }
    if port == 0 || host.is_empty() {
        return None;
    }
    Some((mode.into(), host.to_owned(), port))
}

pub fn identity_matches(before: &Value, now: &Value) -> bool {
    before["pid"].as_u64().is_some_and(|id| id > 0)
        && before["pid"] == now["pid"]
        && before["start_time"].as_f64().is_some_and(|t| t > 0.0)
        && before["start_time"] == now["start_time"]
        && before["home"].is_string()
        && before["home"] == now["home"]
}

crate::native::failure::named! {
    FileChangedSinceBackup: ["RuntimeError", "Exception"],
}

pub const ORDERED_SHOW_PROPS: &[&str] = &[
    "MainPID",
    "ActiveState",
    "UnitFileState",
    "FragmentPath",
    "ExecStart",
    "ControlGroup",
    "Environment",
    "EnvironmentFiles",
    "User",
];

crate::native::patterns::compiled!(
    ENV_FILE_ENTRY_PATTERN,
    r#"(\S+) \(ignore_errors=(yes|no)\)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        environment_variables ["EnvironmentVariables"],
    }
    Entry {
        writer_pid,
    }
}

pub const TIMEOUT: usize = 30;
pub const WINDOWS_REPLACE_TRIES: usize = 10;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Props {
        active_state ["ActiveState"],
        main_pid ["MainPID"] || 0,
        unit_file_state ["UnitFileState"] || "",
    }
    Rec {
        active,
        cwd || null,
        enabled,
        pid,
        scope,
        start_time,
        supervisor,
        unit,
        unit_file_state,
        unit_path,
    }
    Unit {
        kind || "work",
    }
}

crate::native::inputs::required! {
    Again {
        pid,
        start_time,
    }
    Rec {
        backup,
        path,
        scope,
        supervisor,
        unit,
        unit_path,
    }
    State {
        active,
        installed,
        running_pid,
        unit,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Again {
        pid_or_start_time ["pid", "start_time"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Again {
        pid,
        start_time,
    }
    Document {
        webapp,
    }
    Owner {
        pid,
    }
    Providers {
        providers,
    }
    Work {
        active_agents || 0,
        active_work,
    }
}

crate::native::inputs::assign! {
    Document {
        set_webapp ["webapp"],
    }
    State {
        set_active ["active"],
        set_enabled ["enabled"],
        set_installed ["installed"],
        set_running_pid ["running_pid"],
        set_unit ["unit"],
    }
}

crate::native::inputs::checks! {
    Again {
        has_pid ["pid"] truthy,
        start_time_is_null ["start_time"] eq => null,
    }
    Props {
        active_state_is_active ["ActiveState"] eq => "active",
    }
    Rec {
        enabled_is_enabled ["enabled"] eq => "enabled",
        has_active ["active"] truthy,
        has_unit ["unit"] truthy,
        has_unit_path ["unit_path"] truthy,
        scope_is_not_user ["scope"] ne => "user",
        supervisor_is_not_systemd ["supervisor"] ne => "systemd",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unit_arguments_and_names() {
        let argv = exec_start_argv("x argv[]=amateras -p 'two words' serve --port=8000 ; other");
        assert_eq!(backend_runtime(&argv).unwrap().2, 8000);
        assert_eq!(
            unit_environment_names("Environment='ABC=foo bar' A=%%").unwrap(),
            ["ABC", "A"]
        );
        assert!(unit_environment_names("Environment=ABC=%h").is_err());
    }
}
