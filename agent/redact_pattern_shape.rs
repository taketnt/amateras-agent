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

/// Given `pattern[i] == '['`, the index just past the closing `]`.
fn skip_char_class(pattern: &[char], i: usize) -> usize {
    let mut i = i + if pattern.get(i + 1) == Some(&']') {
        2
    } else {
        1
    }; // a leading "]" is literal
    while i < pattern.len() && pattern[i] != ']' {
        i += if pattern[i] == '\\' { 2 } else { 1 };
    }
    i
}

/// True if an open-ended quantifier (`*`, `+`, `{m,}`) starts at `pattern[j]`.
fn unbounded_quantifier_follows(pattern: &[char], j: usize) -> bool {
    match pattern.get(j) {
        Some('*' | '+') => true,
        Some('{') => {
            let body: String = match pattern[j..].iter().position(|&c| c == '}') {
                Some(k) => pattern[j + 1..j + k].iter().collect(),
                None => String::new(),
            };
            // {m,} is open-ended; {m} / {m,n} bounded. Python's isdigit on the head.
            let head = body.strip_suffix(',');
            head.is_some_and(|h| !h.is_empty() && h.chars().all(is_python_digit))
        }
        _ => false,
    }
}

fn is_python_digit(c: char) -> bool {
    crate::utils::text::decimal(c).is_some()
        || matches!(c as u32, 0xb2 | 0xb3 | 0xb9 | 0x2070 | 0x2074..=0x2079 | 0x2080..=0x2089)
}

/// One scan: `(has_top_level_alternation, has_nested_unbounded_repeat)`.
pub fn pattern_structure(pattern: &str) -> (bool, bool) {
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut top_level_alt, mut nested) = (false, false);
    let mut contains_unbounded = vec![false]; // per open group
    let mut i = 0;
    while i < pattern.len() {
        let ch = pattern[i];
        if ch == '\\' {
            i += 2;
            continue;
        }
        if ch == '[' {
            i = skip_char_class(&pattern, i);
        } else if ch == '(' {
            contains_unbounded.push(false);
        } else if ch == ')' {
            let inner = if contains_unbounded.len() > 1 {
                contains_unbounded.pop().unwrap_or(false)
            } else {
                false
            };
            if inner && unbounded_quantifier_follows(&pattern, i + 1) {
                nested = true;
            }
            let last = contains_unbounded.len() - 1;
            contains_unbounded[last] = contains_unbounded[last] || inner;
        } else if ch == '|' && contains_unbounded.len() == 1 {
            top_level_alt = true;
        } else if unbounded_quantifier_follows(&pattern, i) {
            let last = contains_unbounded.len() - 1;
            contains_unbounded[last] = true;
            if ch == '{' {
                // skip the {m,} body (it has a closing brace, or the quantifier test failed)
                if let Some(k) = pattern[i..].iter().position(|&c| c == '}') {
                    i += k;
                }
            }
        }
        i += 1;
    }
    (top_level_alt, nested)
}

#[cfg(test)]
mod upstream_shape_tests {
    use super::*;

    #[test]
    fn alternation_and_nested_repeats() {
        assert_eq!(pattern_structure("ab|.*"), (true, false));
        assert_eq!(pattern_structure("ab(?:x|y)"), (false, false));
        assert_eq!(pattern_structure("(a+)+"), (false, true));
        assert_eq!(pattern_structure("(a{2,})+"), (false, true));
        assert_eq!(pattern_structure("(a{2,3})+"), (false, false));
        assert_eq!(pattern_structure("(a+){2,}"), (false, true));
        assert_eq!(pattern_structure("(a+){2}"), (false, false));
        assert_eq!(pattern_structure(r"[|(]a\|b"), (false, false));
        assert_eq!(pattern_structure("[]|]x"), (false, false));
        assert_eq!(pattern_structure("((a*))*"), (false, true));
        assert_eq!(pattern_structure("a)|b"), (true, false));
        assert_eq!(
            pattern_structure(r"sk-[A-Za-z0-9_-](?:\.?[A-Za-z0-9_-]){9,}+"),
            (false, false)
        );
    }
}
