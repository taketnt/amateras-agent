pub fn normalise_prefix(raw: &str) -> Result<String, u16> {
    let s = raw.trim();
    if matches!(s, "" | "/") {
        return Ok(String::new());
    }
    if s.len() > 1024
        || s.contains("//")
        || s.contains("..")
        || s.split('/').any(|s| s == ".")
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
    {
        return Err(400);
    }
    Ok(format!("/{}", s.trim_matches('/')))
}
