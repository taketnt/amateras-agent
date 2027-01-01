//! Verify manager-provided local service definitions. Only the installed Rust
//! launcher is accepted. No script interpreter, shell or service command runs.
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub type Checks<T> = Result<T, &'static str>;
pub type Properties = BTreeMap<String, String>;
const UNVERIFIED: &str = "service_identity_unverified";
pub const SYSTEMD_IDENTITY_PROPERTIES: &[&str] = &[
    "User",
    "DynamicUser",
    "ExecStart",
    "Environment",
    "EnvironmentFiles",
    "PassEnvironment",
    "UnsetEnvironment",
    "PAMName",
    "RootDirectory",
    "RootImage",
    "ExecStartPre",
    "ExecCondition",
    "DropInPaths",
];
pub const SYSTEMD_OMITTED_WHEN_EMPTY: &[&str] =
    &["EnvironmentFiles", "ExecStartPre", "ExecCondition"];

fn absolute(path: &Path) -> Checks<PathBuf> {
    if !path.is_absolute() {
        return Err(UNVERIFIED);
    }
    path.canonicalize().map_err(|_| UNVERIFIED)
}

fn install_root(home: &Path) -> Option<&Path> {
    let parent = home.parent()?;
    if parent.ends_with(".amateras/profiles") {
        parent.parent()?.parent()
    } else {
        Some(parent)
    }
}

pub fn verify_home(home: &Path, configured: &str) -> Checks<()> {
    let ours = absolute(home)?;
    let theirs = absolute(Path::new(configured))?;
    if ours == theirs {
        return Ok(());
    }
    if install_root(&ours) != install_root(&theirs) {
        Err("foreign_root")
    } else {
        Err("profile_mismatch")
    }
}

pub fn verify_gateway_argv(argv: &[String], home: &Path, launcher: &Path) -> Checks<()> {
    let (program, args) = argv.split_first().ok_or(UNVERIFIED)?;
    if absolute(Path::new(program))? != absolute(launcher)? || !launcher.is_file() {
        return Err(UNVERIFIED);
    }
    let expected = if home.parent().is_some_and(|p| p.ends_with("profiles")) {
        home.file_name()
            .and_then(|s| s.to_str())
            .ok_or(UNVERIFIED)?
    } else {
        "default"
    };
    let mut profile = None;
    let mut filtered = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let named = if matches!(arg, "-p" | "--profile") {
            Some(args.next().ok_or(UNVERIFIED)?)
        } else {
            arg.strip_prefix("--profile=")
        };
        if let Some(name) = named {
            if profile.replace(name).is_some() {
                return Err(UNVERIFIED);
            }
        } else {
            filtered.push(arg);
        }
    }
    if profile.is_some_and(|p| p != expected) {
        return Err("profile_mismatch");
    }
    if !filtered.starts_with(&["gateway", "run"])
        || filtered[2..]
            .iter()
            .any(|arg| !matches!(*arg, "--quiet" | "--external-supervisor"))
    {
        return Err(UNVERIFIED);
    }
    Ok(())
}

fn split_words(text: &str) -> Checks<Vec<String>> {
    if text.contains(['\\', '\0', '\n', '\r']) {
        return Err(UNVERIFIED);
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = None;
    let mut started = false;
    for ch in text.chars() {
        if quoted == Some(ch) {
            quoted = None;
        } else if quoted.is_none() && matches!(ch, '\'' | '"') {
            quoted = Some(ch);
            started = true;
        } else if quoted.is_none() && ch.is_whitespace() {
            if started {
                words.push(std::mem::take(&mut word));
            }
            started = false;
        } else {
            word.push(ch);
            started = true;
        }
    }
    if quoted.is_some() {
        return Err(UNVERIFIED);
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

fn relevant(name: &str) -> bool {
    matches!(name, "HOME" | "AMATERAS_HOME" | "AMATERAS_SUPERVISED_CHILD")
}

pub fn environment_pairs(text: &str) -> Checks<Properties> {
    let mut values = Properties::new();
    for pair in split_words(text)? {
        let (name, value) = pair.split_once('=').ok_or(UNVERIFIED)?;
        if name.is_empty() {
            return Err(UNVERIFIED);
        }
        if relevant(name) {
            values.insert(name.into(), value.into());
        }
    }
    Ok(values)
}

fn manager_value(raw: &str) -> Checks<String> {
    let Some(inner) = raw.strip_prefix("$'") else {
        return if raw.contains(['\\', '\'', '\0']) {
            Err(UNVERIFIED)
        } else {
            Ok(raw.into())
        };
    };
    let mut result = Vec::new();
    let mut bytes = inner.strip_suffix('\'').ok_or(UNVERIFIED)?.bytes();
    while let Some(b) = bytes.next() {
        if b == b'\'' || b == 0 {
            return Err(UNVERIFIED);
        }
        if b != b'\\' {
            result.push(b);
            continue;
        }
        let escape = bytes.next().ok_or(UNVERIFIED)?;
        let value = match escape {
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'v' => 11,
            b'\\' | b'\'' => escape,
            b'0'..=b'3' => {
                let x = bytes
                    .next()
                    .filter(|v| (b'0'..=b'7').contains(v))
                    .ok_or(UNVERIFIED)?;
                let y = bytes
                    .next()
                    .filter(|v| (b'0'..=b'7').contains(v))
                    .ok_or(UNVERIFIED)?;
                (escape - b'0') * 64 + (x - b'0') * 8 + (y - b'0')
            }
            _ => return Err(UNVERIFIED),
        };
        if value == 0 {
            return Err(UNVERIFIED);
        }
        result.push(value);
    }
    String::from_utf8(result).map_err(|_| UNVERIFIED)
}

pub fn manager_environment_pairs(text: &str) -> Checks<Properties> {
    let mut env = Properties::new();
    for line in text.lines().filter(|s| !s.is_empty()) {
        let (key, value) = line.split_once('=').ok_or(UNVERIFIED)?;
        if key.is_empty() {
            return Err(UNVERIFIED);
        }
        if relevant(key) {
            env.insert(key.into(), manager_value(value)?);
        }
    }
    Ok(env)
}

pub fn apply_unset_environment(env: &mut Properties, text: &str) -> Checks<()> {
    for item in split_words(text)? {
        if let Some((name, value)) = item.split_once('=') {
            if env.get(name).is_some_and(|s| s == value) {
                env.remove(name);
            }
        } else {
            env.remove(&item);
        }
    }
    Ok(())
}

pub struct Identity<'a> {
    pub home: &'a Path,
    pub login_home: &'a Path,
    pub launcher: &'a Path,
    pub uid: u32,
    pub username: &'a str,
}

pub fn verify_systemd(
    props: &Properties,
    manager: &str,
    owner: &Identity<'_>,
    system: bool,
) -> Checks<()> {
    if SYSTEMD_IDENTITY_PROPERTIES
        .iter()
        .any(|key| !SYSTEMD_OMITTED_WHEN_EMPTY.contains(key) && !props.contains_key(*key))
        || props["DynamicUser"] != "no"
        || [
            "EnvironmentFiles",
            "PAMName",
            "RootDirectory",
            "RootImage",
            "ExecStartPre",
            "ExecCondition",
        ]
        .iter()
        .any(|key| props.get(*key).is_some_and(|s| !s.is_empty()))
    {
        return Err(UNVERIFIED);
    }
    let account = props["User"].as_str();
    let correct = if account.is_empty() {
        !system || owner.uid == 0
    } else {
        account == owner.username || account.parse::<u32>() == Ok(owner.uid)
    };
    if !correct {
        return Err("service_account_mismatch");
    }
    let mut env = manager_environment_pairs(manager)?;
    if system {
        env.retain(|name, _| {
            props["PassEnvironment"]
                .split_whitespace()
                .any(|key| key == name)
        });
    }
    env.extend(environment_pairs(&props["Environment"])?);
    apply_unset_environment(&mut env, &props["UnsetEnvironment"])?;
    let configured = env
        .get("AMATERAS_HOME")
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env.get("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| owner.login_home.into())
                .join(".amateras")
        });
    verify_home(owner.home, configured.to_str().ok_or(UNVERIFIED)?)?;
    let line = props["ExecStart"]
        .strip_prefix("{ path=")
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(UNVERIFIED)?;
    let (program, rest) = line.split_once(" ; argv[]=").ok_or(UNVERIFIED)?;
    let (cmd, tail) = rest.split_once(" ; ignore_errors=").ok_or(UNVERIFIED)?;
    if cmd.contains(['$', '\\', '{', '}'])
        || tail.contains(['{', '}'])
        || !(tail.starts_with("yes ;") || tail.starts_with("no ;"))
    {
        return Err(UNVERIFIED);
    }
    let argv = split_words(cmd)?;
    if argv.first().map(String::as_str) != Some(program) {
        return Err(UNVERIFIED);
    }
    verify_gateway_argv(&argv, owner.home, owner.launcher)
}

fn strings(value: &Value) -> Checks<Vec<String>> {
    value
        .as_array()
        .ok_or(UNVERIFIED)?
        .iter()
        .map(|s| s.as_str().map(str::to_owned).ok_or(UNVERIFIED))
        .collect()
}

pub fn verify_launchd_plist(definition: &Value, label: &str, owner: &Identity<'_>) -> Checks<()> {
    if definition["Label"] != label
        || ["UserName", "GroupName", "RootDirectory"]
            .iter()
            .any(|k| !definition[*k].is_null() && definition[*k] != "")
    {
        return Err(UNVERIFIED);
    }
    if !definition["Disabled"].is_null() && definition["Disabled"] != false {
        return Err("service_disabled");
    }
    let env = &definition["EnvironmentVariables"];
    verify_home(owner.home, env["AMATERAS_HOME"].as_str().ok_or(UNVERIFIED)?)?;
    if !owner.home.parent().is_some_and(|p| p.ends_with("profiles"))
        && env["AMATERAS_SUPERVISED_CHILD"]
            .as_str()
            .is_none_or(str::is_empty)
    {
        return Err(UNVERIFIED);
    }
    let argv = strings(&definition["ProgramArguments"])?;
    if definition
        .get("Program")
        .is_some_and(|v| v.as_str() != argv.first().map(String::as_str))
    {
        return Err(UNVERIFIED);
    }
    verify_gateway_argv(&argv, owner.home, owner.launcher)
}

/// Accept a host-parsed, single-principal, single-action task only when
/// the direct Rust launcher and the executable's profile are both verified.
pub fn verify_windows_task(task: &Value, owner: &Identity<'_>, sid: &str) -> Checks<()> {
    let principal = &task["principals"][0];
    let action = &task["actions"][0];
    if task["principals"].as_array().map(Vec::len) != Some(1)
        || task["actions"].as_array().map(Vec::len) != Some(1)
        || !principal["group_id"].is_null()
        || principal["run_level"] != "LeastPrivilege"
        || principal["id"].as_str().is_none_or(str::is_empty)
        || principal["id"] != action["context"]
        || action["type"] != "Exec"
    {
        return Err(UNVERIFIED);
    }
    let user = principal["user_id"].as_str().ok_or(UNVERIFIED)?;
    if owner.username.is_empty()
        || sid.is_empty()
        || !(user.eq_ignore_ascii_case(owner.username) || user.eq_ignore_ascii_case(sid))
    {
        return Err("service_account_mismatch");
    }
    if task["enabled"] != true {
        return Err("service_disabled");
    }
    verify_home(owner.home, action["home"].as_str().ok_or(UNVERIFIED)?)?;
    verify_gateway_argv(&strings(&action["argv"])?, owner.home, owner.launcher)
}

pub fn read_definition(file: &File) -> Checks<Vec<u8>> {
    let meta = file.metadata().map_err(|_| UNVERIFIED)?;
    if !meta.is_file() || meta.len() > 1_048_576 {
        return Err(UNVERIFIED);
    }
    let mut data = Vec::new();
    file.take(1_048_577)
        .read_to_end(&mut data)
        .map_err(|_| UNVERIFIED)?;
    if data.len() > 1_048_576 {
        return Err(UNVERIFIED);
    }
    Ok(data)
}

pub fn launcher_text(raw: &[u8]) -> Checks<String> {
    let le = raw.starts_with(&[255, 254]);
    if le || raw.starts_with(&[254, 255]) {
        if raw.len() % 2 != 0 {
            return Err(UNVERIFIED);
        }
        let units: Vec<_> = raw[2..]
            .chunks_exact(2)
            .map(|b| {
                if le {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        return String::from_utf16(&units).map_err(|_| UNVERIFIED);
    }
    std::str::from_utf8(raw)
        .map(|s| s.trim_start_matches('\u{feff}').into())
        .map_err(|_| UNVERIFIED)
}

crate::native::failure::named! {
    LogonOnlyTask: ["Exception"],
}

crate::native::patterns::compiled!(
    PYTHON_EXECUTABLE_PATTERN,
    r#"\A(?:python(?:w|\d+(?:\.\d+)*)?(?:\.exe)?)\z"#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Definition {
        disabled ["Disabled"],
        environment_variables ["EnvironmentVariables"] => {},
        group_name ["GroupName"],
        label ["Label"],
        program_arguments ["ProgramArguments"],
        root_directory ["RootDirectory"],
    }
}

crate::native::inputs::required! {
    Found {
        comment,
    }
    Ns {
        t,
    }
    Props {
        dynamic_user ["DynamicUser"],
        environment ["Environment"],
        exec_start ["ExecStart"],
        pass_environment ["PassEnvironment"],
        unset_environment ["UnsetEnvironment"],
        user ["User"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Definition {
        username_or_groupname_or_rootdirectory ["UserName", "GroupName", "RootDirectory"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Actions {
        context ["Context"],
    }
    Definition {
        user_name ["UserName"],
    }
    Principal {
        id,
    }
}

crate::native::inputs::checks! {
    Definition {
        has_disabled ["Disabled"] truthy,
        has_group_name ["GroupName"] truthy,
        has_root_directory ["RootDirectory"] truthy,
        has_user_name ["UserName"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_values_are_restricted_to_identity() {
        let mut env = manager_environment_pairs("HOME=$'/a\\040b'\nPRIVATE=secret").unwrap();
        assert_eq!(env["HOME"], "/a b");
        assert_eq!(env.len(), 1);
        apply_unset_environment(&mut env, "'HOME=/a b'").unwrap();
        assert!(env.is_empty());
        assert!(manager_environment_pairs("HOME=$'\\400'").is_err());
    }

    #[test]
    fn launcher_encoding_handles_both_byte_orders() {
        assert_eq!(launcher_text(&[254, 255, 0, 65]).unwrap(), "A");
        assert_eq!(launcher_text(&[255, 254, 65, 0]).unwrap(), "A");
        assert!(launcher_text(&[255, 254, 65]).is_err());
    }
}
