use super::proxy_bypass::split_host_port;
use sha2::{Digest, Sha256};
pub fn session_id(raw: &str) -> String {
    if raw.len() <= 256 && raw == raw.trim() && raw.bytes().all(|c| (32..=126).contains(&c)) {
        raw.into()
    } else {
        format!("sid-{:x}", Sha256::digest(raw.as_bytes()))
    }
}
pub fn headers(provider: &str, url: &str, key: &str) -> Option<(&'static str, String)> {
    if key.is_empty() {
        return None;
    }
    let (host, _) = split_host_port(url);
    let matches = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let label = provider.trim().to_ascii_lowercase();
    let name = if matches("commandcode.ai")
        || url.is_empty()
            && matches!(
                label.as_str(),
                "commandcode" | "commandcode-chat" | "commandcode-anthropic"
            ) {
        "CommandCode-Session-Id"
    } else if matches("opencode.ai")
        || url.is_empty() && matches!(label.as_str(), "opencode" | "opencode-zen" | "opencode-go")
    {
        "x-opencode-session"
    } else {
        return None;
    };
    Some((name, session_id(key)))
}

pub fn matches_commandcode_providers(value: &str) -> bool {
    matches!(
        value,
        "commandcode" | "commandcode-chat" | "commandcode-anthropic" | "commandcode-claude"
    )
}

pub const COMMANDCODE_MAX_SESSION_ID_LEN: usize = 256;
