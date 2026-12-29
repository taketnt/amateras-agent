//! Detection-only decoding of ANSI-C quoted shell literals.
use super::parser_budget::{parser_budget, scan_shell, Inconclusive, Kind, Scan};

pub(crate) fn decode(body: &str) -> Scan<String> {
    let mut chars = body.chars().peekable();
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let c = chars.next().ok_or(Inconclusive::Unterminated)?;
        let code = match c {
            'a' => '\x07',
            'b' => '\x08',
            'e' | 'E' => '\x1b',
            'f' => '\x0c',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\x0b',
            '\\' | '\'' | '"' | '?' => c,
            'c' => ((chars.next().ok_or(Inconclusive::Unterminated)? as u32 & 31) as u8) as char,
            'x' | 'u' | 'U' | '0'..='7' => {
                let (radix, max) = match c {
                    'x' => (16, 2),
                    'u' => (16, 4),
                    'U' => (16, 8),
                    _ => (8, 3),
                };
                let mut n = c.to_digit(8).unwrap_or(0);
                let mut len = usize::from(radix == 8);
                while len < max {
                    let Some(d) = chars.peek().and_then(|v| v.to_digit(radix)) else {
                        break;
                    };
                    chars.next();
                    n = n * radix + d;
                    len += 1;
                }
                if len == 0 {
                    return Err(Inconclusive::Unsupported);
                }
                char::from_u32(if radix == 8 { n & 255 } else { n })
                    .ok_or(Inconclusive::Unsupported)?
            }
            _ => {
                out.push('\\');
                c
            }
        };
        if code == '\0' {
            break;
        }
        out.push(code);
    }
    Ok(out)
}
pub fn expand_ansi_c_quotes(command: &str) -> Scan<String> {
    let mut out = String::new();
    scan_shell(command, 0, &mut parser_budget(command), |e| {
        let raw = &command[e.start..e.end];
        if e.kind == Kind::Ansi {
            out.push('\'');
            out.push_str(&decode(&raw[2..raw.len() - 1])?.replace('\'', "'\"'\"'"));
            out.push('\'');
        } else if raw != "\\\n"
            && !(raw == "$" && e.quote.is_none() && command[e.end..].starts_with('"'))
        {
            out.push_str(raw);
        }
        Ok(true)
    })?;
    Ok(out)
}
pub fn escape_bytes_as_text(command: &str) -> Scan<String> {
    let expanded = expand_ansi_c_quotes(command)?;
    let control = |c| matches!(c, '\x1b' | '\u{80}'..='\u{9f}');
    Ok(if expanded.chars().any(control) {
        expanded.replace(control, "_")
    } else {
        command.to_owned()
    })
}
