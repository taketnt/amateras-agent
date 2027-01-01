//! Static preflight checks for cron jobs. Never execute scripts during inspection.
//! Local files and literal commands only. This is not a shell sandbox.
use std::{
    collections::HashSet,
    fmt, fs,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 1 << 20;
const MAX_LINES: usize = 16384;
const MAX_LINE: usize = 65536;
const MAX_PATHS: usize = 1024;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayLifecycleBlocked(pub String);
impl fmt::Display for GatewayLifecycleBlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for GatewayLifecycleBlocked {}

pub fn lifecycle_scan_root_within_budget(text: &str) -> bool {
    text.len() <= MAX_BYTES
        && text.lines().take(MAX_LINES + 1).count() <= MAX_LINES
        && text.lines().all(|line| line.len() <= MAX_LINE)
}

fn executable(token: &str) -> String {
    let name = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    for extension in [".exe", ".com", ".bat", ".cmd", ".ps1"] {
        if let Some(base) = name.strip_suffix(extension) {
            return base.into();
        }
    }
    name
}
fn segments(text: &str) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    let mut words = vec![];
    let mut current = String::new();
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && quote != Some('\'') {
            if let Some(next) = chars.next() {
                if next != '\n' {
                    current.push(next)
                }
            }
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_some() {
            current.push(c);
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c.is_whitespace() || ";&|()\x60".contains(c) {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            if (c == '\n' || !c.is_whitespace()) && !words.is_empty() {
                result.push(std::mem::take(&mut words));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    if !words.is_empty() {
        result.push(words);
    }
    result
}
fn peel(mut words: &[String]) -> &[String] {
    while let Some((first, rest)) = words.split_first() {
        if matches!(
            executable(first).as_str(),
            "sudo"
                | "env"
                | "command"
                | "exec"
                | "nohup"
                | "time"
                | "builtin"
                | "do"
                | "then"
                | "if"
                | "!"
                | "nice"
        ) || first.contains('=')
        {
            words = rest;
            while let Some(flag) = words.first().filter(|v| v.starts_with('-')) {
                let n = if words.len() > 1 && matches!(flag.as_str(), "-u" | "-g") {
                    2
                } else {
                    1
                };
                words = &words[n..];
            }
        } else {
            break;
        }
    }
    words
}
fn launch_submit(words: &[String]) -> bool {
    let w = peel(words);
    w.len() > 1
        && executable(&w[0]) == "launchctl"
        && matches!(w[1].to_ascii_lowercase().as_str(), "submit" | "bootstrap")
}
pub fn contains_launchctl_submit_command(text: &str) -> bool {
    segments(text).iter().any(|w| launch_submit(w))
}

fn host_image(s: &str) -> bool {
    let name = executable(s.trim_matches(['^', '$', '*']));
    matches!(
        name.as_str(),
        "amateras" | "amateras-agent" | "pythonw" | "python3w" | "pypy" | "pypy3"
    ) || name
        .strip_prefix("python")
        .is_some_and(|suffix| suffix.chars().all(|c| c.is_ascii_digit() || c == '.'))
}
fn killer(w: &[String], pid: Option<u32>, host_only: bool) -> bool {
    let Some((exe, args)) = peel(w).split_first() else {
        return false;
    };
    let name = executable(exe);
    let image = matches!(
        name.as_str(),
        "pkill" | "killall" | "taskkill" | "stop-process"
    );
    if !image && name != "kill" {
        return false;
    }
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        match lower.as_str() {
            "-u" | "-g" | "-p" | "-t" | "-s" | "-filt" | "/fi" | "/u" | "/p" | "/s" => {
                skip = true;
                continue;
            }
            "-whatif" if name == "stop-process" => return false,
            "-0" if name == "kill" => return false,
            _ => {}
        }
        if image && host_image(&lower) {
            return true;
        }
        if !host_only
            && pid.is_some_and(|p| p > 0 && lower.trim_start_matches('-').parse::<u32>() == Ok(p))
        {
            return true;
        }
    }
    false
}
pub fn contains_host_interpreter_kill(text: &str) -> bool {
    segments(text).iter().any(|w| killer(w, None, true))
}
fn lifecycle(words: &[String]) -> bool {
    let tokens: Vec<_> = words.iter().map(|s| executable(s)).collect();
    let label = words.join(" ").to_ascii_lowercase();
    let gateway = label.contains("amateras") && label.contains("gateway");
    for (i, t) in tokens.iter().enumerate() {
        let args = &tokens[i + 1..];
        match t.as_str() {
            "amateras" | "amateras-agent" => {
                if args.windows(2).take(8).any(|pair| {
                    pair[0] == "gateway"
                        && matches!(pair[1].as_str(), "stop" | "restart" | "uninstall")
                }) {
                    return true;
                }
            }
            "launchctl" if gateway => {
                return args.iter().any(|s| {
                    matches!(
                        s.as_str(),
                        "kickstart"
                            | "unload"
                            | "load"
                            | "stop"
                            | "restart"
                            | "submit"
                            | "bootstrap"
                            | "bootout"
                            | "remove"
                            | "disable"
                    )
                })
            }
            "systemctl" if gateway => {
                return args
                    .iter()
                    .any(|s| matches!(s.as_str(), "restart" | "stop" | "start"))
            }
            "kill" | "pkill" | "killall" | "taskkill" | "stop-process" if gateway => return true,
            _ => {}
        }
    }
    false
}
fn direct(line: &str) -> bool {
    if segments(line).iter().any(|s| lifecycle(s)) {
        return true;
    }
    let raw: Vec<_> = line
        .split(|c: char| c.is_whitespace() || "'\"();,\x60".contains(c))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    lifecycle(&raw)
}
pub fn first_gateway_lifecycle_match(text: &str) -> Option<&str> {
    text.lines()
        .find(|l| direct(l))
        .or_else(|| direct(text).then_some(text))
}
pub fn contains_gateway_lifecycle_command(text: &str) -> bool {
    first_gateway_lifecycle_match(text).is_some()
}
#[derive(Default)]
struct Walk {
    bytes: usize,
    lines: usize,
    paths: usize,
    visited: HashSet<PathBuf>,
    pid: Option<u32>,
}
fn cloud(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.contains("/Library/CloudStorage/")
        || s.contains("/Library/Mobile Documents/")
        || s.contains("/iCloud Drive/")
}
impl Walk {
    fn file(&mut self, path: &Path, depth: usize) -> Result<bool, String> {
        self.paths += 1;
        if depth > MAX_DEPTH || self.paths > MAX_PATHS {
            return Err("script walk limit exceeded".into());
        }
        if cloud(path) {
            return Err("cloud-synced script path".into());
        }
        let resolved = path
            .canonicalize()
            .map_err(|e| format!("cannot resolve {} ({e})", path.display()))?;
        if cloud(&resolved) {
            return Err("cloud-synced script path".into());
        }
        if !self.visited.insert(resolved.clone()) {
            return Ok(false);
        }
        let meta = fs::metadata(&resolved).map_err(|e| e.to_string())?;
        let limit = MAX_BYTES - self.bytes;
        if !meta.is_file() || meta.len() > limit as u64 {
            return Err("expected a regular script within the read limit".into());
        }
        let framed = super::script_reader::read_script(&resolved, limit);
        let bytes = framed
            .strip_prefix(b"T")
            .ok_or("script was unreadable or unsafe")?;
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        if text.starts_with("SQLite format 3") {
            return Err("binary script refused".into());
        }
        self.scan(
            text,
            resolved.parent(),
            depth,
            resolved.extension().is_some_and(|s| s == "py"),
        )
    }
    fn scan(
        &mut self,
        text: &str,
        cwd: Option<&Path>,
        depth: usize,
        python: bool,
    ) -> Result<bool, String> {
        self.bytes += text.len();
        self.lines += text.lines().count();
        if self.bytes > MAX_BYTES
            || self.lines > MAX_LINES
            || depth > MAX_DEPTH
            || !lifecycle_scan_root_within_budget(text)
        {
            return Err("lifecycle scan budget exhausted".into());
        }
        let clean = text.replace("\\\n", "");
        let data_safe = !clean.contains(['|', '\x60']) && !clean.contains("$(");
        for segment in segments(&clean) {
            let words = peel(&segment);
            let Some((first, args)) = words.split_first() else {
                continue;
            };
            let name = executable(first);
            if data_safe && matches!(name.as_str(), "echo" | "printf" | "grep" | "rg" | "cat") {
                continue;
            }
            if launch_submit(words)
                || killer(words, self.pid, false)
                || lifecycle(words)
                || direct(&words.join(" "))
            {
                return Ok(true);
            }
            if python {
                continue;
            }
            let path = match name.as_str() {
                "sh" | "bash" | "zsh" | "ksh" | "dash" | "fish" | "pwsh" | "powershell" | "cmd" => {
                    if let Some(i) = args.iter().position(|v| {
                        (v.starts_with('-') && v.ends_with('c'))
                            || v.eq_ignore_ascii_case("-command")
                            || v.eq_ignore_ascii_case("/c")
                    }) {
                        if let Some(payload) = args.get(i + 1) {
                            if self.scan(payload, cwd, depth + 1, false)? {
                                return Ok(true);
                            }
                        }
                        continue;
                    }
                    args.iter().find(|s| !s.starts_with('-'))
                }
                "source" | "." => args.first(),
                _ if first.starts_with("./")
                    || first.starts_with("../")
                    || first.ends_with(".sh")
                    || first.ends_with(".bash") =>
                {
                    Some(first)
                }
                _ => None,
            };
            if let Some(path) = path {
                let p = cwd.unwrap_or(Path::new(".")).join(path);
                if self.file(&p, depth + 1)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
pub fn scan_gateway_lifecycle(
    command: &str,
    cwd: Option<&Path>,
    gateway_pid: Option<u32>,
) -> (bool, Option<String>) {
    let mut walk = Walk {
        pid: gateway_pid,
        ..Walk::default()
    };
    match walk.scan(command, cwd, 0, false) {
        Ok(blocked) => (blocked, None),
        Err(message) => (true, Some(message)),
    }
}
pub fn contains_gateway_lifecycle_command_or_referenced_script(
    command: &str,
    cwd: Option<&Path>,
    gateway_pid: Option<u32>,
) -> bool {
    scan_gateway_lifecycle(command, cwd, gateway_pid).0
}
pub fn check_gateway_lifecycle(
    prompt: Option<&str>,
    script: Option<&Path>,
) -> Result<(), GatewayLifecycleBlocked> {
    let mut walk = Walk::default();
    let blocked = walk
        .scan(
            prompt.unwrap_or_default(),
            script.and_then(Path::parent),
            0,
            false,
        )
        .and_then(|found| {
            if found {
                Ok(true)
            } else {
                script.map_or(Ok(false), |p| walk.file(p, 0))
            }
        });
    match blocked {
        Ok(false) => Ok(()),
        Ok(true) => Err(GatewayLifecycleBlocked(
            "Blocked: cron job contains a gateway lifecycle or persistent launchctl operation"
                .into(),
        )),
        Err(e) => Err(GatewayLifecycleBlocked(format!(
            "Blocked: lifecycle preflight could not inspect the job ({e})"
        ))),
    }
}

crate::native::failure::named! {
    @ GatewayLifecycleBlocked: ["ValueError", "Exception"],
}

pub fn matches_shell_command_flags(value: &str) -> bool {
    matches!(value, "-c" | "--command")
}

pub const ORDERED_WHATIF_SWITCHES: &[&str] = &["-whatif", "-wi", "-whatif:$true", "-wi:$true"];

pub fn matches_env_options_with_values(value: &str) -> bool {
    matches!(value, "-u" | "--unset" | "-C" | "--chdir")
}

pub fn matches_env_flags(value: &str) -> bool {
    matches!(
        value,
        "-" | "-i"
            | "--ignore-environment"
            | "-0"
            | "--null"
            | "-S"
            | "--split-string"
            | "-v"
            | "--debug"
    )
}

pub fn matches_whatif_preview_commands(value: &str) -> bool {
    matches!(value, "stop-process" | "spps" | "kill")
}

pub fn matches_stop_process_value_params(value: &str) -> bool {
    matches!(
        value,
        "-id" | "-name" | "-n" | "-processname" | "-inputobject"
    )
}

pub fn matches_shell_options_with_values(value: &str) -> bool {
    matches!(value, "-O" | "+O" | "-o" | "+o")
}

pub fn matches_transparent_command_prefixes(value: &str) -> bool {
    matches!(
        value,
        "sudo"
            | "doas"
            | "env"
            | "nohup"
            | "setsid"
            | "nice"
            | "ionice"
            | "stdbuf"
            | "timeout"
            | "exec"
            | "command"
            | "builtin"
            | "eatmydata"
            | "pkexec"
            | "su"
            | "runuser"
            | "setpriv"
            | "systemd-run"
            | "nsenter"
            | "unshare"
    )
}

pub fn matches_kill_listing_options(value: &str) -> bool {
    matches!(value, "-l" | "-L" | "--list" | "--table")
}

pub fn matches_shell_suffixes(value: &str) -> bool {
    matches!(value, ".sh" | ".bash" | ".zsh" | ".ksh")
}

pub fn matches_kill_signal_value_options(value: &str) -> bool {
    matches!(value, "-s" | "-n" | "--signal")
}

pub fn matches_pid_scan_syntax_prefixes(value: &str) -> bool {
    matches!(
        value,
        "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "!" | "{" | "time"
    )
}

pub const MAX_REFERENCED_SCRIPT_BYTES: usize = 1024 * 1024;
pub const MAX_REFERENCED_SCRIPT_DEPTH: usize = 8;
pub const WORKER_TIMEOUT_S: f64 = 5.0;
pub const MAX_PREFIX_PEELS: usize = 8;
pub const MAX_LIFECYCLE_SCAN_LINES: usize = 16384;
pub const MAX_LIFECYCLE_SCAN_LINE_BYTES: usize = 64 * 1024;
pub const MAX_LIFECYCLE_SCAN_PATHS: usize = 1024;
pub const MAX_LIFECYCLE_SCAN_REMOTE_READS: usize = 64;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_data() {
        for text in [
            "amateras gateway restart",
            "sudo systemctl --user stop amateras-gateway",
            "launchctl kick\"start\" ai.amateras.gateway",
            "sh -c 'amateras gateway stop'",
            "launchctl bootstrap user/test local.plist",
        ] {
            assert_eq!(
                scan_gateway_lifecycle(text, None, None),
                (true, None),
                "{text}"
            );
        }
        for text in [
            "amateras gateway status",
            "echo 'amateras gateway restart'",
            "systemctl stop other",
            "echo launchctl submit",
        ] {
            assert_eq!(
                scan_gateway_lifecycle(text, None, None),
                (false, None),
                "{text}"
            );
        }
    }
    #[test]
    fn process_scope() {
        assert!(contains_host_interpreter_kill("taskkill /F /IM python.exe"));
        assert!(!contains_host_interpreter_kill("pkill -u python chrome"));
        assert!(scan_gateway_lifecycle("kill 1234", None, Some(1234)).0);
        assert!(!scan_gateway_lifecycle("kill 1235", None, Some(1234)).0);
    }
    #[test]
    fn refusal_is_distinct() {
        assert!(
            scan_gateway_lifecycle(&"x".repeat(MAX_LINE + 1), None, None)
                .1
                .is_some()
        );
        assert!(
            check_gateway_lifecycle(None, Some(Path::new("/Library/CloudStorage/missing.sh")))
                .unwrap_err()
                .0
                .contains("cloud")
        );
    }
    #[test]
    fn local_reference() {
        use std::hash::{BuildHasher, RandomState};
        let root =
            std::env::temp_dir().join(format!("aa-guard-{:x}", RandomState::new().hash_one(1)));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("helper.sh"), "amateras gateway restart").unwrap();
        assert_eq!(
            scan_gateway_lifecycle("bash helper.sh", Some(&root), None),
            (true, None)
        );
        assert!(scan_gateway_lifecycle("bash missing.sh", Some(&root), None)
            .1
            .is_some());
        fs::remove_dir_all(root).unwrap();
    }
}
