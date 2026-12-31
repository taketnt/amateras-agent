//! Presentation only. Never use this copy as an allowlist key or as executable text.
use super::redaction::as_read::invisible;
fn hidden(c: char, prose: bool) -> bool {
    if matches!(c, '\n' | '\t') {
        return false;
    }
    c.is_control()
        || matches!(c as u32,0x2028..=0x202e|0x2066..=0x2069)
        || !prose
            && (invisible(c)
                || matches!(c as u32,0x2800|0xe000..=0xf8ff|0xf0000..=0xffffd|0x100000..=0x10fffd))
}
fn visible_line(line: &str, prose: bool, out: &mut String) {
    let mut chars = line.chars().peekable();
    let mut leading = true;
    while let Some(ch) = chars.next() {
        if hidden(ch, prose) {
            let mut count = 1;
            while chars.peek() == Some(&ch) {
                chars.next();
                count += 1
            }
            let n = ch as u32;
            let esc = match n {
                13 => "\\r".into(),
                0..=255 => format!("\\x{n:02x}"),
                256..=65535 => format!("\\u{n:04x}"),
                _ => format!("\\U{n:08x}"),
            };
            if count >= 4 {
                out.push_str(&format!("⟨{esc} ×{count}⟩"))
            } else {
                out.push_str(&esc.repeat(count))
            }
        } else if ch.is_whitespace() {
            let start = out.len();
            let mut count = 1;
            out.push(ch);
            while let Some(&v) = chars.peek() {
                if !v.is_whitespace() || hidden(v, prose) {
                    break;
                }
                chars.next();
                count += 1;
                out.push(v)
            }
            if count > if leading { 64 } else { 20 } {
                out.truncate(start);
                out.push_str(&format!(" ⟨+{count} whitespace chars⟩ "))
            }
        } else {
            out.push(ch)
        }
        leading = false
    }
}
pub fn sanitize_command_for_display(text: &str, prose: bool) -> String {
    let mut out = String::new();
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        visible_line(line.trim_end_matches('\n'), prose, &mut out);
        if !line.ends_with('\n') {
            break;
        }
        out.push('\n');
        let mut blank = vec![];
        let mut count = 0usize;
        while let Some(&s) = lines.peek() {
            if !s.ends_with('\n')
                || !s[..s.len() - 1]
                    .chars()
                    .all(|c| c.is_whitespace() && !hidden(c, prose))
            {
                break;
            }
            if count < 2 {
                blank.push(s)
            }
            count += 1;
            lines.next();
        }
        if count >= 3 {
            out.push_str(&format!("⟨+{count} blank lines⟩\n"))
        } else {
            for s in blank {
                visible_line(s.trim_end_matches('\n'), prose, &mut out);
                out.push('\n')
            }
        }
    }
    out
}
