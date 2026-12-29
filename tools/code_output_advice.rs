use serde_json::Value;
use std::io::{BufRead, Read};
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
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut *r)
            .take((width as u64).saturating_mul(4).saturating_add(6))
            .read_until(b'\n', &mut buf)
        {
            Err(_) | Ok(0) => return false,
            _ => {}
        }
        let s = String::from_utf8_lossy(&buf);
        let line = if first {
            s.strip_prefix('\u{feff}').unwrap_or(&s)
        } else {
            &s
        };
        if line
            .trim_end_matches(['\n', '\r'])
            .chars()
            .nth(width)
            .is_some()
        {
            return true;
        }
        first = false;
    }
}
#[test]
fn counts_unicode_and_skips_bom() {
    assert!(!has_long_line(&mut "\u{feff}日本\nab".as_bytes(), 2));
    assert!(has_long_line(&mut "ab\n日本語".as_bytes(), 2));
    assert!(saved_output_advice("a\"b", None, &Value::Null, None).contains("a\\\"b"));
}
