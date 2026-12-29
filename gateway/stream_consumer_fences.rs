const FENCE: &str = "\x60\x60\x60";
pub fn escape_code_fences_for_display(text: &str) -> String {
    text.replace(FENCE, "\\\x60\\\x60\\\x60")
}
/// Input and result offsets are UTF-8 byte boundaries.
pub fn open_code_fence_span(text: &str, upto: usize) -> Option<(usize, usize)> {
    let head = text.get(..upto)?;
    if head.matches(FENCE).count() % 2 == 0 {
        return None;
    }
    let start = head.rfind(FENCE)?;
    Some((
        start,
        text[start..].find('\n').map_or(text.len(), |i| start + i),
    ))
}
pub fn ensure_closed_code_fences(text: &str) -> String {
    let mut out = text.to_owned();
    if text.matches(FENCE).count() % 2 == 1 {
        out.truncate(out.trim_end_matches('\n').len());
        out.push('\n');
        out.push_str(FENCE);
    }
    let count: usize = out
        .split(FENCE)
        .step_by(2)
        .map(|s| s.matches('\x60').count())
        .sum();
    if count % 2 == 1 {
        out.push('\x60');
    }
    out
}
