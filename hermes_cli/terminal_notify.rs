//! Terminal reports only. The approved terminal host owns writing and local signing.
use super::terminal_env::Env;
use serde_json::json;
use std::path::Path;

fn encode(s: &str) -> String {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in s.as_bytes().chunks(3) {
        let word = u32::from_be_bytes([
            0,
            group[0],
            *group.get(1).unwrap_or(&0),
            *group.get(2).unwrap_or(&0),
        ]);
        for i in 0..4 {
            out.push(if i > group.len() {
                '='
            } else {
                alphabet[((word >> (18 - i * 6)) & 63) as usize] as char
            });
        }
    }
    out
}

pub fn osc9(body: &str) -> String {
    format!(
        "\x1b]9;{}\x07",
        body.chars().filter(|c| !c.is_control()).collect::<String>()
    )
}

pub fn program_status_sequence(
    state: &str,
    kind: &str,
    message: &str,
) -> Result<String, &'static str> {
    if !matches!(state, "idle" | "working" | "done" | "blocked" | "error") {
        return Err("unsupported program status");
    }
    let mut s = format!("\x1b]7501;state={state}:app=amateras");
    if state == "blocked" && matches!(kind, "permission" | "question" | "auth") {
        s.push_str(&format!(":kind={kind}"));
    }
    let mut clean = message
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !clean.is_empty() {
        let mut end = clean.len().min(2048);
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        s.push_str(&format!(":msg={}", encode(&clean)));
    }
    Ok(format!("{s}\x1b\\"))
}

pub fn program_status_clear_sequence() -> &'static str {
    "\x1b]7501;state=clear\x1b\\"
}

fn absolute(path: &str) -> bool {
    !path.contains(char::is_control)
        && (path.starts_with('/')
            || path.starts_with("\\\\")
            || matches!(path.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic()))
}

/// None means clear. The host must approve the exact body and supply its local
/// OSC 7577 SHA-256 trailer. No terminal credential is acquired or transferred.
#[allow(clippy::format_collect)]
pub fn program_resume_sequence(
    pid: u32,
    now: u64,
    argv: Option<&[String]>,
    cwd: Option<&str>,
    approve_and_sign: impl FnOnce(&str) -> Option<[u8; 32]>,
) -> Result<String, &'static str> {
    if pid == 0 || now == 0 {
        return Err("invalid resume owner or time");
    }
    let mut body = format!("pid={pid}:time={now}");
    if let Some(args) = argv {
        if !(1..=64).contains(&args.len())
            || args
                .iter()
                .any(|s| s.len() > 2048 || s.contains(char::is_control))
        {
            return Err("invalid resume arguments");
        }
        let cmd = &args[0];
        if cmd.is_empty() || (!absolute(cmd) && (cmd.starts_with('-') || cmd.contains(['/', '\\'])))
        {
            return Err("invalid resume command");
        }
        body.push_str(":argv=");
        body.push_str(&args.iter().map(|s| encode(s)).collect::<Vec<_>>().join(","));
        if let Some(path) = cwd {
            if !absolute(path) || path.len() > 2048 {
                return Err("invalid resume directory");
            }
            body.push_str(&format!(":cwd={}", encode(path)));
        }
    } else {
        body.push_str(":clear=1");
    }
    if body.len() + 78 > 2048 {
        return Err("report exceeds 2048 bytes");
    }
    let sig = approve_and_sign(&body).ok_or("resume not approved")?;
    let mac = sig.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(format!("\x1b]7577;{body}:mac={mac}\x1b\\"))
}

pub fn warp_supported(env: &Env) -> bool {
    let Some(version) = env.get("WARP_CLIENT_VERSION") else {
        return false;
    };
    env.get("TERM_PROGRAM").is_some_and(|s| s == "WarpTerminal")
        && env
            .get("WARP_CLI_AGENT_PROTOCOL_VERSION")
            .is_some_and(|s| !s.is_empty())
        && !version.is_empty()
        && !["stable", "preview"].iter().any(|&channel| {
            version.contains(channel)
                && version.as_str() <= format!("v0.2026.03.25.08.24.{channel}_05").as_str()
        })
}

pub fn notification_sequence(
    env: &Env,
    cwd: &Path,
    context: &str,
    prompt: bool,
    session_id: &str,
    detail: &str,
) -> String {
    let mut seq = osc9(&format!("Amateras: {context}"));
    if warp_supported(env) {
        let version = env["WARP_CLI_AGENT_PROTOCOL_VERSION"]
            .parse::<i32>()
            .unwrap_or(1)
            .min(1);
        let event = if prompt { "permission_request" } else { "stop" };
        let mut data = json!({"v":version,"agent":"amateras","event":event,"session_id":session_id,
            "cwd":cwd.to_string_lossy(),"project":cwd.file_name().unwrap_or_default().to_string_lossy()});
        let detail = if detail.is_empty() { context } else { detail };
        data[if prompt { "summary" } else { "response" }] =
            json!(detail.chars().take(200).collect::<String>());
        let payload: String = data
            .to_string()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        seq.push_str(&format!("\x1b]777;notify;warp://cli-agent;{payload}\x07"));
    }
    seq
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("OSC7577_TOKEN", InputType::Text, None),
        Input::new(
            "WARP_CLI_AGENT_PROTOCOL_VERSION",
            InputType::Integer,
            Some("1"),
        ),
    ]
};

pub fn lookup_warp_last_broken(key: &str) -> Option<&'static str> {
    match key {
        "stable" => Some("v0.2026.03.25.08.24.stable_05"),
        "preview" => Some("v0.2026.03.25.08.24.preview_05"),
        _ => None,
    }
}

crate::native::patterns::compiled!(C0_AND_DEL_PATTERN, r#"[\x00-\x1f\x7f]"#);

crate::native::patterns::compiled!(PROGRAM_MSG_CONTROLS_PATTERN, r#"[\x00-\x1f\x7f-\x9f]+"#);

crate::native::patterns::compiled!(OSC7577_TOKEN_PATTERN, r#"\A(?:[A-Za-z0-9_-]{22,64})\z"#);

crate::native::patterns::compiled!(OSC7577_CONTROLS_PATTERN, r#"[\x00-\x1f\x7f-\x9f]"#);

crate::native::patterns::compiled!(OSC7577_WIN_DRIVE_PATTERN, r#"\A(?:[A-Za-z]:[\\/])"#);

pub const PROGRAM_MESSAGE_LIMIT: usize = 2048;
pub const OSC7577_MAX_BYTES: usize = 2048;
pub const OSC7577_MAX_ARGV: usize = 64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_controls_and_ignores_unrelated_kind() {
        assert_eq!(osc9("A\x07\x1bB"), "\x1b]9;AB\x07");
        assert_eq!(
            program_status_sequence("idle", "auth", "a\n  b").unwrap(),
            "\x1b]7501;state=idle:app=amateras:msg=YSBi\x1b\\"
        );
        assert_eq!(encode("あa"), "44GCYQ==");
    }

    #[test]
    fn rejects_relative_resume_before_signing() {
        assert!(
            program_resume_sequence(1, 1, Some(&["./run".into()]), None, |_| panic!()).is_err()
        );
        assert!(program_resume_sequence(1, 1, None, None, |_| None).is_err());
    }
}
