const FENCE: &str = "\x60\x60\x60";
pub fn escape_code_fences_for_display(text: &str) -> String {
    text.replace(FENCE, "\\\x60\\\x60\\\x60")
}
/// Input and result offsets are UTF-8 byte boundaries.
pub fn open_code_fence_span(text: &str, upto: usize) -> Option<(usize, usize)> {
    // Python slices past the end as the whole text.
    let head = text.get(..upto.min(text.len()))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_open_close_and_escape() {
        assert_eq!(escape_code_fences_for_display("a```b"), "a\\`\\`\\`b");
        let text = "x\n```py\nprint(1)";
        assert_eq!(open_code_fence_span(text, 5), Some((2, 7)));
        assert_eq!(open_code_fence_span(text, 100), Some((2, 7)));
        assert_eq!(open_code_fence_span("```a```", 7), None);
        assert_eq!(
            ensure_closed_code_fences("```py\ncode\n\n"),
            "```py\ncode\n```"
        );
        assert_eq!(ensure_closed_code_fences("use `x"), "use `x`");
        assert_eq!(ensure_closed_code_fences("```a```"), "```a```");
        assert_eq!(ensure_closed_code_fences(""), "");
    }
}
