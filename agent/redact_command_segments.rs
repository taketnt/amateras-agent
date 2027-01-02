//! Segment command text for display without expansion or execution.
pub fn segments(input: &str) -> Vec<&str> {
    let mut result = vec![];
    let mut quote = None;
    let mut escaped = false;
    let mut start = 0;
    for (i, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if q == ch {
                quote = None
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            quote = Some(ch);
            continue;
        }
        if matches!(ch, ';' | '|' | '&' | '\n') {
            if start < i {
                result.push(&input[start..i])
            }
            result.push(&input[i..i + 1]);
            start = i + 1
        }
    }
    if start < input.len() {
        result.push(&input[start..])
    }
    result
}

/// Pipeline/sequence segments, split only on unquoted `| ; &`. Backslash is not an escape.
pub fn command_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut buf = String::new();
    let mut quote = None;
    let strip = |s: &str| s.trim_matches(crate::utils::text::whitespace).to_owned();
    for ch in command.chars() {
        if let Some(q) = quote {
            buf.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            buf.push(ch);
            continue;
        }
        if matches!(ch, '|' | ';' | '&') {
            let seg = strip(&buf);
            if !seg.is_empty() {
                segments.push(seg);
            }
            buf.clear();
            continue;
        }
        buf.push(ch);
    }
    let seg = strip(&buf);
    if !seg.is_empty() {
        segments.push(seg);
    }
    segments
}

#[test]
fn quoted_separators_stay_in_one_segment() {
    assert_eq!(
        command_segments(r#"awk '{print $1; print $2}' f | grep "a|b" && cat C:\x\.env;"#),
        vec![
            "awk '{print $1; print $2}' f",
            r#"grep "a|b""#,
            r"cat C:\x\.env"
        ]
    );
    assert_eq!(command_segments(" \u{1f}| ;"), Vec::<String>::new());
}
