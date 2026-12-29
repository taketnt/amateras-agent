//! Keep implicit host directories out of remote backends.
pub fn resolve_placeholder_terminal_cwd<'a>(
    configured: &'a str,
    backend: &str,
    messaging: Option<&'a str>,
    mount: bool,
    home: &'a str,
) -> Option<&'a str> {
    let placeholder = |s: &str| matches!(s, "" | "." | "auto" | "cwd");
    if !placeholder(configured) {
        return Some(configured);
    }
    let path = messaging.unwrap_or_default().trim();
    match backend.trim().to_ascii_lowercase().as_str() {
        "" | "local" => Some(if path.is_empty() { home } else { path }),
        "docker" if mount && !placeholder(path) => Some(path),
        _ => None,
    }
}
