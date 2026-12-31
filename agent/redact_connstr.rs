use regex_lite::Regex;
use std::sync::LazyLock;
/// A quoted connection value may itself contain semicolons. Only resume at
/// the next known field after its closing quote.
pub fn mask(text: &str) -> String {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(?:pwd|password|passwd|sslpassword|accountkey|sharedaccesskey|clientsecret|accesskey|secretaccesskey)\s*=\s*"#).expect("connection credentials")
    });
    let mut out = String::new();
    let mut rest = text;
    while let Some(m) = KEY.find(rest) {
        out.push_str(&rest[..m.end()]);
        rest = &rest[m.end()..];
        let end = match rest.chars().next() {
            Some(c @ ('"' | '\'' | '{')) => {
                let end = if c == '{' { '}' } else { c };
                let mut iter = rest.char_indices().skip(1).peekable();
                let mut close = rest.len();
                while let Some((i, ch)) = iter.next() {
                    if ch == '\\' {
                        iter.next();
                        continue;
                    }
                    if ch == end {
                        if iter.peek().is_some_and(|(_, v)| *v == end) {
                            iter.next();
                            continue;
                        }
                        close = i + 1;
                        break;
                    }
                }
                close
            }
            _ => rest.find(';').unwrap_or(rest.len()),
        };
        out.push_str("***");
        rest = &rest[end..]
    }
    out.push_str(rest);
    out
}
