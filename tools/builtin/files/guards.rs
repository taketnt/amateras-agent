use super::binary::*;
use std::path::{Component, Path};
pub const READ_DEDUP_STATUS_MESSAGE:&str="File unchanged since last read. The content from the earlier read_file result in this conversation is still current — refer to that instead of re-reading.";
pub fn sensitive_path(path: &Path) -> bool {
    [
        "/etc",
        "/boot",
        "/dev",
        "/proc",
        "/sys",
        "/usr/lib/systemd",
        "/private/etc",
        "/private/var/db",
        "/private/var/root",
        "/var/run/docker.sock",
        "/run/docker.sock",
    ]
    .iter()
    .any(|p| path.starts_with(p))
        || path.components().any(|p| {
            matches!(
                p.as_os_str()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
                ".ssh" | ".gnupg" | ".aws" | ".amateras" | ".git" | ".kube" | ".azure" | ".codex"
            )
        })
}
pub fn validate_relative(path: &str) -> Result<(), &'static str> {
    let p = Path::new(path);
    if path.is_empty()
        || path.len() > 4096
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || sensitive_path(p)
        || p.components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err("workspace-relative path required");
    }
    for part in path.split('/') {
        let name = part.to_ascii_lowercase();
        if name == ".env"
            || name.starts_with(".env.")
            || name.starts_with(".amateras-tmp.")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || matches!(
                name.as_str(),
                "credentials"
                    | "credentials.json"
                    | "id_rsa"
                    | "id_ed25519"
                    | ".netrc"
                    | ".npmrc"
                    | "shell-hooks-allowlist.json"
            )
        {
            return Err("protected path");
        }
    }
    Ok(())
}
pub fn protected_instruction(path: &str) -> bool {
    matches!(
        path.rsplit('/')
            .next()
            .unwrap_or("")
            .to_lowercase()
            .as_str(),
        "agents.md" | "claude.md" | "soul.md" | ".cursorrules"
    )
}
pub fn looks_like_read_file_line_numbered_content(text: &str) -> bool {
    let mut n = 0usize;
    let mut seq = Vec::new();
    for line in text.lines().map(str::trim_start).filter(|s| !s.is_empty()) {
        n += 1;
        if let Some(i) = line
            .split_once('|')
            .and_then(|(a, _)| a.parse::<u64>().ok())
        {
            seq.push(i);
        }
    }
    seq.len() >= 2
        && seq.len() * 5 >= n * 3
        && seq.windows(2).all(|p| p[0].checked_add(1) == Some(p[1]))
}
pub fn is_internal_file_tool_content(text: &str) -> bool {
    (text.trim().len() <= 2 * READ_DEDUP_STATUS_MESSAGE.len()
        && text.contains(READ_DEDUP_STATUS_MESSAGE))
        || looks_like_read_file_line_numbered_content(text)
}
pub fn check_write(path: &str, text: &str) -> Result<(), &'static str> {
    validate_relative(path)?;
    if has_binary_extension(path)
        || has_opaque_document_extension(path)
        || is_pdf_path(path)
        || text.contains('\0')
    {
        return Err("binary or opaque document");
    }
    if is_internal_file_tool_content(text) {
        return Err("file tool metadata cannot be written");
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    Cfg {
        security_protected_instruction_files ["security", "protected_instruction_files"] => true,
        security_protected_instruction_extra_patterns ["security", "protected_instruction_extra_patterns"] => [],
    }
    Config {
        env_type,
        container_persistent => true,
    }
}

pub fn prefix_sensitive_path_prefixes(value: &str) -> bool {
    [
        "/etc/",
        "/boot/",
        "/usr/lib/systemd/",
        "/private/etc/",
        "/private/var/db/",
        "/private/var/root/",
    ]
    .iter()
    .any(|part| value.starts_with(part))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        approved,
        message,
    }
}

pub const PROTECTED_PREVIEW_MAX_CHARS: usize = 1500;
pub const FILE_DIFF_MAX_CHARS: usize = 40_000;
pub const PROTECTED_DIFF_MAX_CHARS: usize = 400_000;
pub const PROTECTED_DIFF_MAX_LINES: usize = 4_000;

crate::native::inputs::required! {
    Decision {
        cancelled,
    }
    Match {
        lead,
        value,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        container_persistent => true,
        env_type,
    }
    Decision {
        cancelled,
        choice,
        notify_failed,
        resolved,
    }
}

crate::native::inputs::assign! {
    Result {
        set_resolved_path ["resolved_path"],
    }
}

crate::native::inputs::checks! {
    Config {
        env_type_is_docker ["env_type"] eq => "docker",
    }
    Decision {
        has_cancelled ["cancelled"] truthy,
        has_notify_failed ["notify_failed"] truthy,
    }
    Result {
        has_approved ["approved"] truthy,
    }
}
