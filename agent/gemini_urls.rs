//! Offline recognition of Vertex endpoints. Other origins cannot be selected here.
pub const VERTEX_EXPRESS_BASE_URL: &str =
    "https://aiplatform.googleapis.com/v1beta1/publishers/google";
pub fn is_vertex_express_base_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if lower.contains(['?', '#', '\\', '@', '%'])
        || lower.contains("/endpoints/")
        || lower.split('/').any(|p| matches!(p, "." | ".."))
        || lower.contains(char::is_whitespace)
    {
        return false;
    }
    let Some(rest) = lower.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    host == "aiplatform.googleapis.com"
        || host
            .strip_suffix("-aiplatform.googleapis.com")
            .is_some_and(|s| {
                !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
}
pub fn normalize_gemini_base_url(url: &str) -> Option<String> {
    if !is_vertex_express_base_url(url) {
        return None;
    }
    let mut trimmed = url.trim().trim_end_matches('/').to_owned();
    if trimmed.to_ascii_lowercase().ends_with("/openai") {
        trimmed.truncate(trimmed.len() - 7);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("/publishers/google") {
        return Some(trimmed);
    }
    let tail = lower.rsplit('/').next()?;
    let version = tail.strip_prefix('v').is_some_and(|s| {
        let rem = s.trim_start_matches(|c: char| c.is_ascii_digit());
        s.len() > rem.len()
            && rem
                .strip_prefix("alpha")
                .or_else(|| rem.strip_prefix("beta"))
                .unwrap_or(rem)
                .bytes()
                .all(|b| b.is_ascii_digit())
    });
    if !lower.contains("/projects/") && !version {
        trimmed.push_str("/v1beta1");
    }
    Some(format!("{trimmed}/publishers/google"))
}
pub fn is_native_gemini_base_url(url: &str) -> bool {
    is_vertex_express_base_url(url)
        && !url
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase()
            .ends_with("/openai")
}

crate::native::patterns::compiled!(
    API_VERSION_SEGMENT_PATTERN,
    r#"(?i)\A(?:^v\d+(?:alpha|beta)?\d*$)"#
);
