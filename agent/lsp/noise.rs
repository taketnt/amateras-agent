//! Keep uncertain findings. An embedding Python parser can provide exact
//! ASCII self access positions via drop_at_positions.
use serde_json::Value;
use std::collections::HashSet;
fn missing(diag: &Value) -> bool {
    let marker = match diag["code"].as_str() {
        Some("missing-attribute" | "attr-defined") => "has no attribute",
        Some("reportAttributeAccessIssue") => "is unknown",
        _ => return false,
    };
    diag["message"].as_str().is_some_and(|s| s.contains(marker))
}
pub fn drop_at_positions(
    mut diagnostics: Vec<Value>,
    positions: &HashSet<(usize, usize)>,
) -> Vec<Value> {
    diagnostics.retain(|d| {
        let start = &d["range"]["start"];
        let at = start["line"].as_u64().zip(start["character"].as_u64());
        !(missing(d) && at.is_some_and(|(l, c)| positions.contains(&(l as usize, c as usize))))
    });
    diagnostics
}
fn identifier(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}
fn scan(text: &str) -> Option<HashSet<(usize, usize)>> {
    let mut positions = HashSet::new();
    let mut classes: Vec<(usize, bool)> = Vec::new();
    let mut triple: Option<u8> = None;
    let mut nesting = Vec::new();
    let mut continued = false;
    for (line, s) in text.lines().enumerate() {
        let bytes = s.as_bytes();
        let indent = bytes.iter().take_while(|&&b| b == b' ').count();
        if bytes.get(indent) == Some(&b'\t') {
            return None;
        }
        let was_continued = continued || triple.is_some() || !nesting.is_empty();
        let mut code = bytes.to_vec();
        let mut i = 0;
        while i < bytes.len() {
            if let Some(q) = triple {
                if bytes[i..].starts_with(&[q; 3]) {
                    code[i..i + 3].fill(b' ');
                    i += 3;
                    triple = None;
                } else if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    code[i..i + 2].fill(b' ');
                    i += 2;
                } else {
                    code[i] = b' ';
                    i += 1;
                }
                continue;
            }
            match bytes[i] {
                b'#' => {
                    code[i..].fill(b' ');
                    break;
                }
                q @ (b'\'' | b'"') => {
                    if bytes[i..].starts_with(&[q; 3]) {
                        triple = Some(q);
                        code[i..i + 3].fill(b' ');
                        i += 3;
                    } else {
                        let start = i;
                        i += 1;
                        loop {
                            match bytes.get(i).copied()? {
                                b'\\' => i += 2,
                                c if c == q => {
                                    i += 1;
                                    break;
                                }
                                _ => i += 1,
                            }
                        }
                        code[start..i].fill(b' ');
                    }
                }
                c @ (b'(' | b'[' | b'{') => {
                    nesting.push(c);
                    i += 1;
                }
                b')' | b']' | b'}' => {
                    if !matches!(
                        (nesting.pop()?, bytes[i]),
                        (b'(', b')') | (b'[', b']') | (b'{', b'}')
                    ) {
                        return None;
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        let clean = std::str::from_utf8(&code).ok()?.trim();
        continued = clean.ends_with('\\');
        if clean.is_empty() {
            continue;
        }
        if !was_continued {
            while classes.last().is_some_and(|(n, _)| *n >= indent) {
                classes.pop();
            }
            if let Some(rest) = clean.strip_prefix("class ") {
                let name = rest.trim_start().split([' ', ':', '(', '[']).next()?;
                if name.is_empty()
                    || !name.bytes().all(identifier)
                    || (!rest.contains(':') && nesting.is_empty())
                {
                    return None;
                }
                classes.push((indent, name.ends_with("Mixin")));
                continue;
            }
        }
        if !s.is_ascii() || !classes.last().is_some_and(|(_, m)| *m) {
            continue;
        }
        for (pos, token) in code.windows(4).enumerate() {
            if token != b"self"
                || (pos > 0 && identifier(code[pos - 1]))
                || code[..pos].iter().rev().find(|c| !c.is_ascii_whitespace()) == Some(&b'.')
            {
                continue;
            }
            let mut j = pos + 4;
            while code.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            if code.get(j) != Some(&b'.') {
                continue;
            }
            j += 1;
            while code.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            if code
                .get(j)
                .is_some_and(|&c| c == b'_' || c.is_ascii_alphabetic())
            {
                positions.insert((line, pos));
                positions.insert((line, j));
            }
        }
    }
    (nesting.is_empty() && triple.is_none() && !continued).then_some(positions)
}
pub fn drop_mixin_self_attributes(
    path: &str,
    text: Option<&str>,
    diagnostics: Option<Vec<Value>>,
) -> Option<Vec<Value>> {
    let rows = diagnostics?;
    if (path.ends_with(".py") || path.ends_with(".pyi")) && rows.iter().any(missing) {
        if let Some(positions) = text.and_then(scan) {
            return Some(drop_at_positions(rows, &positions));
        }
    }
    Some(rows)
}

crate::native::inputs::fields! {
    @module option_inputs;
    Diag {
        code,
        message || "",
        range || {},
    }
}
