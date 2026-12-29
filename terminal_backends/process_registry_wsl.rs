//! Recognize the launcher itself, whose lifetime can differ from its Linux workers.
pub fn is_wsl_launcher_command(command: &str) -> bool {
    let raw = command.trim_start();
    let Some(first) = raw.split_whitespace().next() else {
        return false;
    };
    let launcher = |s: &str| {
        let base = s
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(s)
            .trim_matches(['\'', '"']);
        base.eq_ignore_ascii_case("wsl") || base.eq_ignore_ascii_case("wsl.exe")
    };
    if launcher(first) {
        return true;
    }
    let mut token = String::new();
    let mut quote = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
            continue;
        }
        if quote.is_none() {
            if c.is_whitespace() {
                break;
            }
            if matches!(c, '\'' | '"') {
                quote = Some(c);
                continue;
            }
        }
        if c == '\\'
            && quote != Some('\'')
            && chars
                .peek()
                .is_some_and(|next| next.is_whitespace() || matches!(*next, '\'' | '"'))
        {
            if let Some(next) = chars.next() {
                token.push(next)
            }
        } else {
            token.push(c)
        }
    }
    quote.is_none() && launcher(&token)
}
