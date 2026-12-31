//! Inspect optional masking expressions before accepting a regex.
pub fn structure(pattern: &str) -> Option<(usize, bool)> {
    let mut escaped = false;
    let mut class = false;
    let mut depth = 0usize;
    let mut groups = 0;
    let mut unbounded = false;
    for c in pattern.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            ']' if class => class = false,
            _ if class => {}
            '[' => class = true,
            '(' => {
                depth += 1;
                groups += 1
            }
            ')' => depth = depth.checked_sub(1)?,
            '*' | '+' => unbounded = true,
            _ => {}
        }
    }
    (!class && !escaped && depth == 0).then_some((groups, unbounded))
}
