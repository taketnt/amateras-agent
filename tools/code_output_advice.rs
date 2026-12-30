use serde_json::Value;
use std::io::BufRead;
/// The caller supplies an already authorized stream. This function never opens the path.
pub fn saved_output_advice(
    path: &str,
    text: Option<&str>,
    cfg: &Value,
    reader: Option<&mut dyn BufRead>,
) -> String {
    let width = super::results::get_max_line_length(cfg);
    let quoted = Value::String(path.into());
    let long = match text {
        Some(s) => s.split('\n').any(|line| line.chars().nth(width).is_some()),
        None => reader.is_some_and(|r| has_long_line(r, width)),
    };
    if long {
        format!("It has lines over {width} characters, which read_file cuts and offset cannot reach. Read {quoted} in character ranges starting at [0:12000] and advance the range instead of re-running.")
    } else {
        format!("page it with read_file(path={quoted}, offset=...) instead of re-running.")
    }
}
fn has_long_line(r: &mut dyn BufRead, width: usize) -> bool {
    let mut first = true;
    let mut line = Vec::new();
    let limit = width.saturating_mul(4).saturating_add(3);
    loop {
        let Ok(chunk) = r.fill_buf() else {
            return false;
        };
        let end = chunk.iter().position(|b| matches!(b, b'\r' | b'\n'));
        let n = end.unwrap_or(chunk.len());
        // Even with a leading BOM and four bytes per character this line is too long.
        if n > limit - line.len() {
            return true;
        }
        line.extend_from_slice(&chunk[..n]);
        if end.is_some() || chunk.is_empty() {
            let text = String::from_utf8_lossy(&line);
            let text = if first {
                text.strip_prefix('\u{feff}').unwrap_or(&text)
            } else {
                &text
            };
            if text.chars().nth(width).is_some() {
                return true;
            }
            if chunk.is_empty() {
                return false;
            }
            line.clear();
            first = false;
        }
        r.consume(n + usize::from(end.is_some()));
    }
}
#[test]
fn counts_unicode_and_skips_bom() {
    assert!(!has_long_line(&mut "\u{feff}日本\nab".as_bytes(), 2));
    assert!(has_long_line(&mut "ab\n日本語".as_bytes(), 2));
    assert!(saved_output_advice("a\"b", None, &Value::Null, None).contains("a\\\"b"));
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn stream_newlines() {
        for (s, long) in [
            ("\u{feff}日本\rab\r\ncd", false),
            ("ab\r日本語", true),
            ("ab\r\u{feff}ab", true),
            ("ab\rcd\ref\rgh\rij", false),
        ] {
            assert_eq!(
                has_long_line(&mut std::io::BufReader::with_capacity(1, s.as_bytes()), 2),
                long
            );
        }
    }
}
