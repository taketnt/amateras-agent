/// Wait for a complete URL when a login program emits output in chunks.
pub fn take_url(output: &str, ended: bool) -> Option<&str> {
    let start = output
        .match_indices("https://")
        .chain(output.match_indices("http://"))
        .map(|(i, _)| i)
        .min()?;
    let tail = &output[start..];
    let end = tail.find(|c: char| c.is_whitespace() || "'\"<>".contains(c));
    if end.is_none() && !ended {
        return None;
    }
    let url = &tail[..end.unwrap_or(tail.len())];
    (!url.chars().any(char::is_control)).then_some(url)
}
