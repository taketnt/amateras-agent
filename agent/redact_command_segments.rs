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
