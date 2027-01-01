//! Recursive longest contiguous matches, with no popular-line exclusion.
use serde_json::{json, Value};
use std::collections::HashMap;
fn lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if i < start {
            continue;
        }
        if matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            out.push(&text[start..i]);
            start = i
                + c.len_utf8()
                + usize::from(c == '\r' && text.as_bytes().get(i + 1) == Some(&b'\n'));
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}
pub fn build_line_shift(pre_text: &str, post_text: &str) -> impl Fn(usize) -> Option<usize> {
    let old = lines(pre_text);
    let new = lines(post_text);
    let identical = old == new;
    let anchor = new.len().checked_sub(1);
    let mut map = vec![None; old.len()];
    if !identical {
        let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
        for (j, &s) in new.iter().enumerate() {
            positions.entry(s).or_default().push(j);
        }
        let mut todo = vec![(0, old.len(), 0, new.len())];
        let mut run = vec![0usize; new.len() + 1];
        let mut stamp = vec![0usize; new.len() + 1];
        let mut epoch = 1usize;
        while let Some((a, b, c, d)) = todo.pop() {
            epoch += 1;
            let (mut x, mut y, mut best) = (a, c, 0);
            for (i, &s) in old.iter().enumerate().take(b).skip(a) {
                epoch += 1;
                let Some(js) = positions.get(s) else {
                    continue;
                };
                for &j in js[js.partition_point(|&j| j < c)..js.partition_point(|&j| j < d)]
                    .iter()
                    .rev()
                {
                    let n = if stamp[j] + 1 == epoch { run[j] + 1 } else { 1 };
                    run[j + 1] = n;
                    stamp[j + 1] = epoch;
                    let pair = (i + 1 - n, j + 1 - n);
                    if n > best || (n == best && pair < (x, y)) {
                        best = n;
                        (x, y) = pair;
                    }
                }
            }
            if best == 0 {
                continue;
            }
            for k in 0..best {
                map[x + k] = Some(y + k);
            }
            if a < x && c < y {
                todo.push((a, x, c, y));
            }
            if x + best < b && y + best < d {
                todo.push((x + best, b, y + best, d));
            }
        }
    }
    move |line| {
        if identical {
            Some(line)
        } else {
            map.get(line).copied().unwrap_or(anchor)
        }
    }
}
fn number(v: &Value, default: usize) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or(default)
}
pub fn shift_diagnostic_range(
    diag: &Value,
    shift: impl Fn(usize) -> Option<usize>,
) -> Option<Value> {
    if !diag.is_object() {
        return None;
    }
    let (start, end) = (&diag["range"]["start"], &diag["range"]["end"]);
    let old = number(&start["line"], 0);
    let line = shift(old)?;
    let last = shift(number(&end["line"], old)).unwrap_or(line);
    let mut out = diag.clone();
    out["range"] = json!({"start":{"line":line,"character":number(&start["character"],0)},
        "end":{"line":last,"character":number(&end["character"],0)}});
    Some(out)
}
pub fn shift_baseline(diags: &[Value], shift: impl Fn(usize) -> Option<usize>) -> Vec<Value> {
    diags
        .iter()
        .filter_map(|d| shift_diagnostic_range(d, &shift))
        .collect()
}

crate::native::inputs::fields! {
    @module option_inputs;
    Diag {
        range || {},
    }
    Rng {
        end || {},
        start || {},
    }
    Start {
        line => 0,
    }
}
