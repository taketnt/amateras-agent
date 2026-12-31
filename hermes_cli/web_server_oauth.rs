pub fn truncate_token(raw: &str, visible: usize) -> String {
    let tail = if raw.matches('.').count() >= 2 {
        raw.rsplit('.').next().unwrap_or("")
    } else {
        raw
    };
    if tail.is_empty() {
        return String::new();
    }
    let len = tail.chars().count();
    if len <= visible {
        return "…".into();
    }
    format!("…{}", tail.chars().skip(len - visible).collect::<String>())
}
