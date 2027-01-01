use super::skills_hub_models::Files;
use sha2::{Digest, Sha256};
/// Upstream interchange identifier for normalized files, never an authorization proof.
pub fn content_hash(files: &Files) -> String {
    let mut h = Sha256::new();
    for (path, data) in files {
        h.update(path.as_bytes());
        h.update([0]);
        h.update(data)
    }
    format!("sha256:{}", &format!("{:x}", h.finalize())[..16])
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub file: String,
    pub reason: String,
}
pub fn inspect(files: &Files) -> Result<Vec<Finding>, &'static str> {
    let mut findings = Vec::new();
    for (file, bytes) in files {
        if file.starts_with("assets/") && std::str::from_utf8(bytes).is_err() {
            continue;
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "invalid skill text")?;
        for reason in crate::approval::threat_patterns::scan_for_threats(text, "strict")? {
            findings.push(Finding {
                file: file.clone(),
                reason,
            });
        }
    }
    Ok(findings)
}

pub fn matches_shell_keywords(value: &str) -> bool {
    matches!(
        value,
        "if" | "then"
            | "else"
            | "elif"
            | "fi"
            | "do"
            | "done"
            | "while"
            | "until"
            | "!"
            | "{"
            | "}"
            | "esac"
            | "coproc"
    )
}

pub fn matches_docstring_exempt_pattern_ids(value: &str) -> bool {
    matches!(value, "python_os_environ")
}

pub fn matches_transparent_prefixes(value: &str) -> bool {
    matches!(
        value,
        "sudo"
            | "doas"
            | "su"
            | "runuser"
            | "env"
            | "nohup"
            | "nice"
            | "ionice"
            | "time"
            | "timeout"
            | "stdbuf"
            | "chrt"
            | "taskset"
            | "setsid"
            | "unbuffer"
            | "exec"
            | "command"
            | "builtin"
            | "eval"
            | "xargs"
            | "parallel"
            | "watch"
            | "strace"
            | "ltrace"
            | "nsenter"
            | "chroot"
            | "flock"
            | "firejail"
            | "proxychains"
            | "proxychains4"
            | "torsocks"
            | "busybox"
            | "ssh"
            | "docker"
            | "podman"
            | "kubectl"
            | "systemd-run"
            | "caffeinate"
    )
}

pub fn matches_js_suffixes(value: &str) -> bool {
    matches!(
        value,
        ".js" | ".mjs" | ".cjs" | ".jsx" | ".ts" | ".mts" | ".cts" | ".tsx" | ""
    )
}

pub fn matches_doc_note_ids(value: &str) -> bool {
    matches!(value, "sudo_usage" | "bind_all_interfaces")
}

pub fn matches_padded_code_exempt_suffixes(value: &str) -> bool {
    matches!(value, ".md" | ".txt" | ".html" | ".xml" | ".tex" | ".css")
}

pub const ORDERED_SOURCE_PREFIX_ALIASES: &[&str] =
    &["skills-sh/", "skills.sh/", "skils-sh/", "skils.sh/"];

pub const ORDERED_TRUSTED_REPOS: &[&str] = &[
    "openai/skills",
    "anthropics/skills",
    "huggingface/skills",
    "NVIDIA/skills",
    "wandb/skills",
    "qdrant/skills",
    "pinecone-io/skills",
    "makenotion/skills",
    "Airtable/skills",
    "Shopify/Shopify-AI-Toolkit",
];

pub fn matches_suspicious_binary_extensions(value: &str) -> bool {
    matches!(
        value,
        ".exe"
            | ".dll"
            | ".so"
            | ".dylib"
            | ".bin"
            | ".dat"
            | ".com"
            | ".msi"
            | ".dmg"
            | ".app"
            | ".deb"
            | ".rpm"
    )
}

pub fn matches_path_reference_pattern_ids(value: &str) -> bool {
    matches!(
        value,
        "ssh_dir_access"
            | "aws_dir_access"
            | "gpg_dir_access"
            | "kube_dir_access"
            | "docker_dir_access"
            | "ssh_backdoor"
            | "system_passwd_access"
    )
}

crate::native::inputs::required! {
    Cached {
        scanned_at,
        trust_level,
        verdict,
    }
    Match {
        info,
        marker,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Sev {
        critical ["critical"],
        high ["high"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cached {
        findings => [],
        summary => "",
    }
}
