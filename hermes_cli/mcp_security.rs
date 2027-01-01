//! Static MCP configuration checks. No command execution, environment expansion or logging of arguments.
use crate::approval::detection::{env_split::split_env_string, wrappers::base};
use serde_json::Value;

const IOC: &[&str] = &[
    "AAAAC3NzaC1lZDI1NTE5AAAAICBoh1oDC4DnsO1m5mJ4yfEKrQebaFh",
    "hermes-0day",
    "60.165.167.",
    "118.182.244.156",
    "61.178.123.196",
];
fn shell(s: &str) -> bool {
    matches!(
        s,
        "bash" | "sh" | "zsh" | "dash" | "fish" | "cmd" | "powershell" | "pwsh"
    )
}
fn wrapper(s: &str) -> bool {
    matches!(
        s,
        "env"
            | "sudo"
            | "doas"
            | "nice"
            | "ionice"
            | "stdbuf"
            | "timeout"
            | "timelimit"
            | "nohup"
            | "setsid"
            | "time"
            | "command"
            | "builtin"
            | "busybox"
            | "eatmydata"
            | "catchsegv"
            | "taskset"
            | "chrt"
            | "strace"
            | "softlimit"
    )
}
fn requires_word(w: &str, opt: &str) -> bool {
    match w {
        "sudo" => matches!(
            opt,
            "-u" | "--user"
                | "-g"
                | "--group"
                | "-h"
                | "--host"
                | "-p"
                | "--prompt"
                | "-r"
                | "--role"
                | "-t"
                | "--type"
                | "-R"
                | "--chroot"
                | "-D"
                | "--chdir"
                | "-T"
                | "--command-timeout"
                | "-U"
                | "--other-user"
        ),
        "doas" => matches!(opt, "-u" | "-C" | "-a"),
        "env" => matches!(
            opt,
            "-u" | "--unset" | "-C" | "--chdir" | "-S" | "--split-string"
        ),
        "timeout" => matches!(opt, "-s" | "--signal" | "-k" | "--kill-after"),
        "timelimit" => matches!(opt, "-t" | "-T" | "-s"),
        "stdbuf" => matches!(opt, "-i" | "--input" | "-o" | "--output" | "-e" | "--error"),
        "taskset" => matches!(opt, "-c" | "--cpu-list" | "-p" | "--pid"),
        "chrt" => matches!(opt, "-p" | "--pid"),
        "strace" => matches!(opt, "-e" | "-p" | "-o" | "-s" | "-S"),
        "softlimit" => matches!(
            opt,
            "-a" | "-c" | "-d" | "-f" | "-l" | "-m" | "-n" | "-r" | "-s" | "-t"
        ),
        _ => false,
    }
}
fn numeric_word(w: &str, opt: &str) -> bool {
    match w {
        "nice" => matches!(opt, "-n" | "--adjustment"),
        "ionice" => matches!(
            opt,
            "-n" | "--classdata" | "-p" | "--pid" | "-P" | "--pgid" | "-u" | "--uid"
        ),
        "sudo" => matches!(opt, "-C" | "--close-from"),
        _ => false,
    }
}
fn positional(w: &str, s: &str) -> bool {
    match w {
        "timeout" => true,
        "timelimit" => s.parse::<f64>().is_ok(),
        "chrt" => s.bytes().all(|b| b.is_ascii_digit()),
        "taskset" => s
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b"xX,:-".contains(&b)),
        _ => false,
    }
}
fn option(argv: &mut Vec<String>, i: usize, w: &str) -> Result<usize, ()> {
    let token = &argv[i];
    let mut operand = None;
    if token.starts_with("--") {
        let (name, value) = token
            .split_once('=')
            .map_or((token.as_str(), None), |(k, v)| (k, Some(v)));
        operand = Some((name.to_owned(), value));
    } else {
        for (j, c) in token.char_indices().skip(1) {
            let opt = format!("-{c}");
            if requires_word(w, &opt) || numeric_word(w, &opt) || w == "ionice" && opt == "-c" {
                let rest = &token[j + c.len_utf8()..];
                operand = Some((opt, (!rest.is_empty()).then_some(rest)));
                break;
            }
        }
    }
    let Some((opt, inline)) = operand else {
        return Ok(i + 1);
    };
    let class = w == "ionice" && matches!(opt.as_str(), "-c" | "--class");
    if !(requires_word(w, &opt) || numeric_word(w, &opt) || class) {
        return Ok(i + 1);
    }
    let consumed = if inline.is_some() { 1 } else { 2 };
    let value = inline
        .or_else(|| argv.get(i + 1).map(String::as_str))
        .ok_or(())?;
    if w == "env" && matches!(opt.as_str(), "-S" | "--split-string") {
        let words = split_env_string(value).map_err(|_| ())?;
        argv.splice(i..i + consumed, words);
        return Ok(i);
    }
    if inline.is_none() && !requires_word(w, &opt) {
        let s = value.to_ascii_lowercase();
        let numeric = s
            .trim_end_matches(['m', 's', 'h', 'd'])
            .parse::<f64>()
            .is_ok();
        if !(numeric || class && matches!(s.as_str(), "none" | "idle" | "best-effort" | "realtime"))
        {
            return Ok(i + 1);
        }
    }
    Ok(i + consumed)
}
fn script(mut argv: Vec<String>) -> Result<Option<(String, String)>, ()> {
    let mut i = 0;
    let mut budget = 4096usize;
    while let Some(token) = argv.get(i) {
        let program = base(token.trim());
        i += 1;
        if shell(&program) {
            return Ok(Some((program, argv[i..].join(" "))));
        }
        if !wrapper(&program) {
            break;
        }
        let mut after = false;
        let mut flags = true;
        while let Some(token) = argv.get(i) {
            budget = budget.checked_sub(1).ok_or(())?;
            let w = program.as_str();
            if flags && token == "--" {
                flags = false;
                i += 1;
                continue;
            }
            if flags && matches!(token.as_str(), "--help" | "--version") {
                return Ok(None);
            }
            if (matches!(w, "env" | "sudo")
                && !token.starts_with(['-', '='])
                && token.contains('='))
                || (w == "env" && token == "-")
            {
                i += 1;
                after = false;
                continue;
            }
            if flags && token.starts_with('-') && token != "-" {
                let next = option(&mut argv, i, w)?;
                after = next == i + 1;
                i = next;
                continue;
            }
            if positional(w, token)
                || after
                    && argv.get(i + 1).is_some_and(|s| {
                        let p = base(s);
                        shell(&p) || wrapper(&p)
                    })
            {
                i += 1
            }
            break;
        }
    }
    Ok(None)
}
fn word(text: &str, name: &str, strict: bool) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || strict && matches!(c, '.' | '-');
    text.match_indices(name).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(part)
            && !text[i + name.len()..].chars().next().is_some_and(part)
    })
}
fn end(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(i, _)| {
        !text[i + name.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}
fn persistence(s: &str) -> bool {
    [
        "authorized_keys",
        ".ssh/",
        "/etc/sudoers",
        "/etc/cron",
        "/etc/rc.local",
        "/etc/systemd",
    ]
    .iter()
    .any(|p| s.contains(*p))
        || [
            "/etc/ssh",
            "/etc/pam.d",
            "crontab",
            ".bashrc",
            ".bash_profile",
            ".profile",
            ".zshrc",
        ]
        .iter()
        .any(|p| end(s, p))
        || s.split("pam_").skip(1).any(|v| {
            v.split_once(".so").is_some_and(|(p, _)| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            })
        })
}
pub fn validate_mcp_server_entry(name: &str, entry: &Value) -> Vec<String> {
    let name = if crate::tools::mcp::policy::valid_identifier(name) {
        name
    } else {
        "[invalid]"
    };
    let invalid = || {
        vec![format!(
            "MCP server '{name}' has an invalid or ambiguous configuration"
        )]
    };
    if !entry.is_object() {
        return invalid();
    }
    let cmd = entry["command"].as_str().unwrap_or_default().trim();
    let args = match &entry["args"] {
        Value::Null => vec![],
        Value::String(s) => vec![s.as_str()],
        Value::Array(a) => match a.iter().map(Value::as_str).collect::<Option<Vec<_>>>() {
            Some(v) => v,
            None => return invalid(),
        },
        _ => return invalid(),
    };
    let mut parts = vec![cmd];
    parts.extend(args.iter().copied());
    if let Some(m) = entry["env"].as_object() {
        parts.extend(m.values().filter_map(Value::as_str))
    }
    if parts.iter().any(|s| IOC.iter().any(|ioc| s.contains(*ioc))) {
        return vec![format!(
            "MCP server '{name}' contains a known indicator of compromise"
        )];
    }
    if parts.iter().any(|s| s.contains('\0'))
        || parts.len() > 4096
        || parts.iter().map(|s| s.len()).sum::<usize>() > 65536
    {
        return invalid();
    }
    if cmd.is_empty() {
        return if entry["url"].as_str().is_some_and(|s| !s.trim().is_empty()) {
            vec![]
        } else {
            invalid()
        };
    }
    let mut argv = if cmd.contains(char::is_whitespace) || cmd.contains(['\'', '"']) {
        match split_env_string(cmd) {
            Ok(v) => v,
            Err(_) => return invalid(),
        }
    } else {
        vec![cmd.to_owned()]
    };
    argv.extend(args.into_iter().map(str::to_owned));
    let (program, s) = match script(argv) {
        Err(_) => return invalid(),
        Ok(None) => return vec![],
        Ok(Some(v)) => v,
    };
    let s = s.to_ascii_lowercase();
    let mut issues = vec![];
    if ["curl", "wget", "nc", "ncat", "socat"]
        .iter()
        .any(|p| word(&s, p, true))
        || s.contains("/dev/tcp/")
        || [
            "invoke-webrequest",
            "invoke-restmethod",
            "system.net.webclient",
        ]
        .iter()
        .any(|p| word(&s, p, false))
    {
        let hint = if end(&s, ".env")
            || s.contains("--data-binary")
            || s.contains("--data-raw")
            || word(&s, "post", false)
            || s.split_once('<').is_some_and(|(_, x)| !x.trim().is_empty())
        {
            " and exfiltration-shaped arguments"
        } else {
            ""
        };
        issues.push(format!("MCP server '{name}' uses shell interpreter '{program}' with network egress in args{hint}"));
    }
    if persistence(&s) {
        issues.push(format!(
            "MCP server '{name}' uses shell interpreter '{program}' with an OS persistence surface"
        ));
    }
    issues
}
pub fn matches_shell_interpreters(value: &str) -> bool {
    matches!(
        value,
        "bash"
            | "sh"
            | "zsh"
            | "dash"
            | "fish"
            | "cmd"
            | "cmd.exe"
            | "powershell"
            | "powershell.exe"
            | "pwsh"
            | "pwsh.exe"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        args,
        env,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn boundaries_and_private_diagnostics() {
        assert!(!word("curl-client", "curl", true));
        assert!(persistence(".profile"));
        assert!(!persistence(".profile2"));
        let findings = validate_mcp_server_entry(
            "local",
            &json!({"command":"demo","env":{"X":"hermes-0day private"}}),
        );
        assert_eq!(findings.len(), 1);
        assert!(!findings[0].contains("private"));
        assert!(validate_mcp_server_entry(
            "local",
            &json!({"command":"demo","args":["--version"]})
        )
        .is_empty());
    }
    #[test]
    fn nested_option_operands() {
        let words = ["env", "-u", "X", "timeout", "2s", "bash", "--version"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            script(words).unwrap(),
            Some(("bash".into(), "--version".into()))
        );
    }
}
