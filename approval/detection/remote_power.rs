//! Inspect the remote command in an SSH invocation without contacting a host.
use super::wrappers::{segments, Incomplete, Segment};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    System,
    Init,
    Manager,
}
pub fn remote_command(args: &[String]) -> Result<Option<String>, Incomplete> {
    let (mut options, mut host, mut i) = (true, false, 0);
    while let Some(arg) = args.get(i) {
        if matches!(arg.as_str(), "<" | ">" | ">>") {
            return Err(Incomplete);
        }
        if options && arg == "--" {
            options = false;
            i += 1;
            continue;
        }
        if options && arg.starts_with('-') && arg.len() > 1 {
            for (j, c) in arg.char_indices().skip(1) {
                if "GVNO".contains(c) {
                    return Ok(None);
                }
                if "BbcDEeFIiJLlmOoPpQRSWw".contains(c) {
                    let val = if j + c.len_utf8() == arg.len() {
                        i += 1;
                        args.get(i).ok_or(Incomplete)?.as_str()
                    } else {
                        &arg[j + c.len_utf8()..]
                    };
                    if c == 'o'
                        && ["remotecommand", "proxycommand", "localcommand"]
                            .iter()
                            .any(|key| val.to_ascii_lowercase().starts_with(*key))
                    {
                        return Err(Incomplete);
                    }
                    break;
                }
            }
        } else if !host {
            if arg.trim().is_empty() {
                return Err(Incomplete);
            }
            host = true;
        } else {
            return Ok(Some(args[i..].join(" ")));
        }
        i += 1;
    }
    Ok(None)
}
fn data_only(s: &Segment) -> bool {
    let Some(i) = s.chain.last() else {
        return false;
    };
    let parent = s.words[*i].rsplit_once('/').map(|v| v.0).unwrap_or("");
    matches!(
        parent,
        "" | "/bin" | "/usr/bin" | "/usr/local/bin" | "/sbin" | "/usr/sbin"
    ) && matches!(
        s.program().as_str(),
        "echo"
            | "printf"
            | "last"
            | "lastb"
            | "grep"
            | "egrep"
            | "fgrep"
            | "zgrep"
            | "cat"
            | "head"
            | "tail"
            | "wc"
            | "journalctl"
            | "uptime"
            | "who"
            | "w"
            | "ls"
            | "date"
            | "hostname"
            | "uname"
            | "true"
            | "false"
            | "test"
            | "["
    )
}
fn scan(
    text: &str,
    depth: usize,
    checks: &mut usize,
    remaining: &mut usize,
) -> Result<Option<PowerAction>, Incomplete> {
    if depth > 3 {
        return Err(Incomplete);
    }
    for s in segments(text)? {
        let program = s.program();
        if program == "ssh" {
            if let Some(payload) = remote_command(s.args())? {
                *checks += 1;
                if *checks > 64 || payload.len() > *remaining {
                    return Err(Incomplete);
                }
                *remaining -= payload.len();
                if let Some(kind) = scan(&payload, depth + 1, checks, remaining)? {
                    return Ok(Some(kind));
                }
            }
            continue;
        }
        if depth == 0 || data_only(&s) {
            continue;
        }
        let power = |v: &str| matches!(v, "shutdown" | "reboot" | "poweroff" | "halt" | "kexec");
        if power(&program) {
            return Ok(Some(PowerAction::System));
        }
        if matches!(program.as_str(), "init" | "telinit")
            && s.args().iter().any(|w| matches!(w.as_str(), "0" | "6"))
        {
            return Ok(Some(PowerAction::Init));
        }
        if program == "systemctl" && s.args().iter().any(|w| power(&w.to_ascii_lowercase())) {
            return Ok(Some(PowerAction::Manager));
        }
        if s.args().iter().any(|w| {
            w.to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(power)
        }) {
            return Err(Incomplete);
        }
    }
    Ok(None)
}
pub fn detect_remote_power(command: &str) -> Result<Option<PowerAction>, Incomplete> {
    let mut checks = 0;
    let mut remaining = 16384;
    scan(command, 0, &mut checks, &mut remaining)
}
pub fn requires_review(command: &str) -> bool {
    !matches!(detect_remote_power(command), Ok(None))
}

pub const ORDERED_POWER_DESCRIPTIONS: &[&str] = &[
    "system shutdown/reboot",
    "init 0/6 (shutdown/reboot)",
    "systemctl poweroff/reboot",
    "telinit 0/6 (shutdown/reboot)",
];

pub const MAX_REMOTE_CHECKS: usize = 64;
pub const MAX_REMOTE_CHARS: usize = 16384;
