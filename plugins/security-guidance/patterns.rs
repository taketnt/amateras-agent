use super::Finding;
use std::path::Path;

#[cfg(feature = "extended")]
#[path = "patterns.patch.rs"]
mod patch;
#[cfg(not(feature = "extended"))]
pub(super) use check_original as check;
#[cfg(feature = "extended")]
pub(super) use patch::check;

pub(super) fn check_original(path: &Path, text: &str, line: usize, out: &mut Vec<Finding>) {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if (name == ".env" || name.starts_with(".env.")) && !text.starts_with('#') {
        let entry = text
            .strip_prefix("export")
            .filter(|s| s.starts_with(char::is_whitespace))
            .unwrap_or(text);
        if let Some((key, value)) = entry.split_once('=') {
            let value = value.split('#').next().unwrap_or_default().trim();
            if key.trim() == "NODE_TLS_REJECT_UNAUTHORIZED"
                && matches!(value, "0" | "\"0\"" | "'0'")
            {
                out.push(Finding {
                    id: "env.node-tls.v1",
                    line,
                    advice: "Remove the TLS override and configure a trusted CA.",
                });
            }
        }
    }
    if path
        .parent()
        .is_some_and(|p| p.ends_with(".github/workflows"))
        && matches!(
            path.extension().and_then(|v| v.to_str()),
            Some("yaml" | "yml")
        )
    {
        if let Some((key, value)) = text.split_once(':') {
            if key.trim() == "permissions"
                && matches!(
                    value.split('#').next().unwrap_or_default().trim(),
                    "write-all" | "\"write-all\"" | "'write-all'"
                )
            {
                out.push(Finding {
                    id: "workflow.permissions.v1",
                    line,
                    advice: "Grant only the permissions required by this job.",
                });
            }
        }
    }
}
