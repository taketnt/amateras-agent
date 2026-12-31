//! Spoken rendering passes run before clipping, in source order.
use super::streaming::spoken_prefix;
pub fn strip_nonspoken_blocks(text: &str) -> String {
    let s = spoken_prefix(text).0;
    let mut footer = false;
    s.split('\n')
        .filter(|line| {
            if footer && line.starts_with([' ', '\t']) && line.trim_start().starts_with('•') {
                return false;
            }
            footer = line.trim_start().strip_prefix('⚠').is_some_and(|tail| {
                tail.trim_start_matches('\u{fe0f}')
                    .trim_start()
                    .starts_with("File-mutation verifier:")
            });
            !footer
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn unescape(text: &str) -> String {
    let mut tail = text;
    let mut output = String::new();
    while let Some((before, rest)) = tail.split_once('&') {
        output.push_str(before);
        let Some(i) = rest.bytes().take(32).position(|b| b == b';') else {
            output.push('&');
            tail = rest;
            continue;
        };
        let decoded = match &rest[..i] {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            "hellip" => Some('…'),
            "euro" => Some('€'),
            "pound" => Some('£'),
            "deg" => Some('°'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            code if code.starts_with("#x") || code.starts_with("#X") => {
                u32::from_str_radix(&code[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            code if code.starts_with('#') => code[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(c) = decoded {
            output.push(c);
            tail = &rest[i + 1..];
        } else {
            output.push('&');
            tail = rest;
        }
    }
    output.push_str(tail);
    output
}
fn paired(s: &str, marker: &str, discard: bool) -> String {
    let mut out = String::new();
    let mut tail = s;
    while let Some((a, b)) = tail.split_once(marker) {
        let Some((inner, rest)) = b.split_once(marker) else {
            break;
        };
        out.push_str(a);
        if discard {
            out.push(' ');
        } else if inner.is_empty() {
            out.push_str(marker);
            out.push_str(marker);
        } else {
            out.push_str(inner);
        }
        tail = rest;
    }
    out.push_str(tail);
    out
}
fn links(s: &str) -> String {
    let mut out = String::new();
    let mut tail = s;
    while let Some((before, rest)) = tail.split_once('[') {
        let Some((label, target)) = rest.split_once("](") else {
            break;
        };
        let mut depth = 1;
        let end = target.char_indices().find(|(_, ch)| {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => (),
            }
            depth == 0
        });
        let Some((i, _)) = end else { break };
        if let Some(prefix) = before.strip_suffix('!') {
            out.push_str(prefix);
            out.push(' ');
            out.push_str(label);
            out.push(' ');
        } else {
            out.push_str(before);
            out.push_str(label);
        }
        tail = &target[i + 1..];
    }
    out.push_str(tail);
    out
}
pub fn strip_markdown_for_tts(text: &str) -> String {
    let s = links(&paired(&unescape(text), "\x60\x60\x60", true));
    let mut rendered = String::new();
    for word in s.split_inclusive(char::is_whitespace) {
        if let Some((i, marker)) = ["http://", "https://", "MEDIA:"]
            .iter()
            .filter_map(|m| word.find(m).map(|i| (i, *m)))
            .min_by_key(|p| p.0)
        {
            rendered.push_str(&word[..i]);
            if marker == "MEDIA:" {
                rendered.push(' ');
                let trimmed = word.trim_end();
                rendered.push_str(
                    &trimmed[trimmed
                        .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']'])
                        .len()..],
                );
            }
            rendered.push_str(&word[word.trim_end().len()..]);
        } else {
            rendered.push_str(word);
        }
    }
    for marker in ["\x60", "**", "__", "*", "_", "~~"] {
        rendered = paired(&rendered, marker, false);
    }
    let mut lines = Vec::new();
    for raw in rendered.split('\n') {
        let mut line = raw.trim_start();
        let n = line.bytes().take_while(|b| *b == b'#').count();
        if raw.len() - line.len() <= 3 && (1..=6).contains(&n) && line[n..].starts_with([' ', '\t'])
        {
            lines.push(format!(
                "{}\0",
                line[n..].trim().trim_end_matches('#').trim_end()
            ));
            continue;
        }
        if let Some(tail) = line.strip_prefix('>') {
            line = tail.trim_start();
        }
        let n = line.bytes().take_while(u8::is_ascii_digit).count();
        if (line.starts_with(['-', '+', '*']) || n > 0 && line[n..].starts_with(['.', ')']))
            && line[n + 1..].starts_with(char::is_whitespace)
        {
            line = line[n + 1..].trim_start();
        }
        if line.trim().len() >= 3 && line.trim().bytes().all(|b| b"-*_".contains(&b)) {
            line = "";
        }
        lines.push(
            line.split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("; "),
        );
    }
    lines.join("\n")
}
fn number(s: &str, currency: bool) -> usize {
    let mut i = usize::from(!currency && s.starts_with(['+', '-']));
    let mut digits = 0;
    while let Some(b) = s.as_bytes().get(i) {
        if b.is_ascii_digit() {
            digits += 1;
        } else if !(currency && *b == b',') {
            break;
        }
        i += 1;
    }
    if digits == 0 {
        return 0;
    }
    while s[..i].ends_with(',') {
        i -= 1;
    }
    if s[i..].starts_with('.') && s.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1 + s[i + 1..].bytes().take_while(u8::is_ascii_digit).count();
    }
    i
}
fn word<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    if !s.get(..p.len())?.eq_ignore_ascii_case(p) {
        return None;
    }
    let tail = &s[p.len()..];
    (!tail.starts_with(|c: char| c.is_alphanumeric() || c == '_')).then_some(tail)
}
fn degrees(s: &str) -> Option<(&str, &'static str)> {
    let rest = s.strip_prefix('°')?;
    for (k, w) in [("c", "degrees Celsius"), ("f", "degrees Fahrenheit")] {
        if let Some(tail) = word(rest.trim_start(), k) {
            return Some((tail, w));
        }
    }
    Some((rest, "degrees"))
}
pub fn normalize_symbols_for_tts(text: &str) -> String {
    let normalized = text
        .replace(['\u{a0}', '\u{2007}', '\u{202f}'], " ")
        .replace('−', "-")
        .replace('…', "...");
    let mut tail = normalized.as_str();
    let mut out = String::new();
    'scan: while let Some(ch) = tail.chars().next() {
        for (currency, name) in [
            ("NZ$", "New Zealand dollars"),
            ("A$", "Australian dollars"),
            ("US$", "US dollars"),
            ("€", "euros"),
            ("£", "pounds"),
            ("$", "dollars"),
        ] {
            if tail
                .get(..currency.len())
                .is_some_and(|v| v.eq_ignore_ascii_case(currency))
            {
                let rest = tail[currency.len()..].trim_start();
                let n = number(rest, true);
                if n > 0 {
                    out.push_str(&rest[..n]);
                    out.push(' ');
                    out.push_str(name);
                    tail = &rest[n..];
                    continue 'scan;
                }
            }
        }
        let n = number(tail, false);
        if n > 0 {
            out.push_str(&tail[..n]);
            tail = &tail[n..];
            let next = tail.trim_start();
            if let Some(rest) = next.strip_prefix(['-', '–', '—']) {
                let rest = rest.trim_start();
                let size = number(rest, false);
                if size > 0 {
                    if let Some((after, label)) = degrees(rest[size..].trim_start()) {
                        if label != "degrees" {
                            out.push_str(" to ");
                            out.push_str(&rest[..size]);
                            out.push(' ');
                            out.push_str(label);
                            tail = after;
                            continue;
                        }
                    }
                }
            }
            if let Some((after, label)) = degrees(next) {
                out.push(' ');
                out.push_str(label);
                tail = after;
                continue;
            }
            if let Some(after) = next.strip_prefix('%') {
                out.push_str(" percent");
                tail = after;
                continue;
            }
            if let Some(rest) = word(next, "km")
                .and_then(|s| s.trim_start().strip_prefix('/'))
                .and_then(|s| word(s.trim_start(), "h"))
            {
                out.push_str(" kilometres per hour");
                tail = rest;
                continue;
            }
            for (unit, label) in [
                ("mm", " millimetres"),
                ("cm", " centimetres"),
                ("m", " metres"),
            ] {
                if let Some(rest) = word(next, unit) {
                    out.push_str(label);
                    tail = rest;
                    continue 'scan;
                }
            }
            if let Some(rest) = next
                .strip_prefix('/')
                .map(str::trim_start)
                .filter(|s| s.starts_with(|c: char| c.is_ascii_alphabetic()))
            {
                out.push_str(" per ");
                tail = rest;
                continue;
            }
            continue;
        }
        if let Some((rest, label)) = degrees(tail) {
            if label == "degrees" {
                out.push(' ');
            }
            out.push_str(label);
            tail = rest;
            continue;
        }
        match ch {
            '•' | '◦' | '▪' | '▫' => out.push(' '),
            '&' => out.push_str(" and "),
            '→' | '⇒' => out.push_str(" to "),
            '≈' | '~' => out.push_str(" about "),
            '\u{1f1e6}'..='\u{1f1ff}'
            | '\u{1f300}'..='\u{1f64f}'
            | '\u{1f680}'..='\u{1faff}'
            | '☀'..='➿'
            | '\u{fe0e}'
            | '\u{fe0f}' => (),
            _ => out.push(ch),
        }
        tail = &tail[ch.len_utf8()..];
    }
    out
}
fn dense(token: &str) -> bool {
    if token.contains('@') {
        return false;
    }
    let date: Vec<_> = token.split(['-', '/']).collect();
    if (2..=3).contains(&date.len())
        && date[0].len() == 4
        && date[1..].iter().all(|s| (1..=2).contains(&s.len()))
        && date.iter().all(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    let mut phone: Vec<_> = token.trim_end_matches('.').split(['-', '.']).collect();
    if phone.len() == 4 && phone[0] == "1" {
        phone.remove(0);
    }
    if phone.iter().map(|s| s.len()).eq([3, 3, 4])
        && phone.iter().all(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    if ["~/", "./", "../", "/"]
        .iter()
        .any(|p| token.starts_with(p))
    {
        return true;
    }
    let lower = token.to_ascii_lowercase();
    let extensions="wav ogg mp3 flac m4a aac py pyc ts tsx js jsx mjs cjs json yaml yml toml md mdx txt csv xlsx xls pdf png jpg jpeg gif webp svg log sql sh bash zsh rs go java rb php html css lock tar gz zip db sqlite sqlite3 onnx pt bin env ini conf cfg xml";
    if lower.split('.').skip(1).any(|tail| {
        extensions
            .split_whitespace()
            .any(|ext| word(tail, ext).is_some())
    }) {
        return true;
    }
    if token.as_bytes().windows(36).any(|s| {
        s.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    }) {
        return true;
    }
    if !token.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    let separators = ['_', '.', '/']
        .into_iter()
        .filter(|c| token.contains(*c))
        .count();
    let hyphens = token.matches('-').count();
    (7..=64).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit())
        || separators >= 2
        || hyphens >= 2
        || token.contains('/')
        || hyphens >= 1 && separators >= 1
}
pub fn prune_identifier_tokens_for_tts(text: &str) -> String {
    let mut tail = text;
    let mut out = String::new();
    while let Some(c) = tail.chars().next() {
        let size = tail
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || b"_./~@-".contains(b))
            .count();
        if size == 0 {
            out.push(c);
            tail = &tail[c.len_utf8()..];
            continue;
        }
        let token = &tail[..size];
        tail = &tail[size..];
        if matches!(
            token.to_ascii_lowercase().as_str(),
            "sha"
                | "sha1"
                | "sha-1"
                | "sha256"
                | "sha-256"
                | "sha512"
                | "sha-512"
                | "sha3"
                | "blake2"
                | "blake2a"
                | "blake2b"
                | "md5"
                | "crc3"
                | "crc32"
        ) {
            let after = tail.trim_start_matches(|x: char| x == ':' || x.is_whitespace());
            let count = after
                .bytes()
                .take(64)
                .take_while(u8::is_ascii_hexdigit)
                .count();
            if after.len() < tail.len() && count >= 7 {
                tail = &after[count..];
                out.push(' ');
                continue;
            }
        }
        out.push_str(if dense(token) { " " } else { token });
    }
    out
}
fn terminal(s: &str) -> String {
    let trim = s.trim();
    let head = trim.trim_end_matches([':', ';']);
    if head != trim && !head.is_empty() && !head.ends_with(|c: char| c.is_ascii_digit()) {
        format!("{head}.")
    } else {
        trim.into()
    }
}
pub fn smooth_whitespace_for_tts(text: &str) -> String {
    let pauses = text
        .lines()
        .filter(|s| {
            !s.trim_matches(|c: char| c.is_whitespace() || c == '\0')
                .is_empty()
        })
        .take(2)
        .count()
        > 1;
    let mut heading = None::<String>;
    let mut lines = Vec::<String>::new();
    for raw in text.lines() {
        let mut s = raw.trim().trim_end_matches('\0').trim().to_string();
        if s.is_empty() {
            if heading.is_none() && lines.last().is_some_and(|s| !s.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        if raw.trim_end().ends_with('\0') {
            if let Some(h) = heading.replace(s.trim_end_matches(['.', ':', ';', ',']).into()) {
                lines.push(format!("{h}."));
            }
            continue;
        }
        if let Some(h) = heading.take() {
            s = format!("{h}, {s}");
        }
        if pauses && !s.ends_with(['.', '!', '?']) {
            s = s.trim_end_matches([':', ';']).trim_end().to_owned();
            s.push('.');
        }
        lines.push(s);
    }
    if let Some(h) = heading {
        lines.push(format!("{h}."));
    }
    let s = lines.join("\n");
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, ' ' | '\t') && out.ends_with([' ', '\t']) {
            continue;
        }
        if ",.;:!?".contains(c) {
            while out.ends_with(char::is_whitespace) {
                out.pop();
            }
            if c == '.' && out.ends_with("...") {
                continue;
            }
            let insert = !out.ends_with(|b: char| b.is_ascii_alphanumeric())
                && chars.peek().is_some_and(char::is_ascii_alphabetic);
            out.push(c);
            if insert {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    terminal(&out)
}
pub fn flatten_newlines_for_payload(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        if !out.is_empty() {
            if !out.ends_with(['.', '!', '?', ':', ';', ',']) {
                out.push('.');
            }
            out.push(' ');
        }
        out.push_str(line);
    }
    terminal(
        &out.replace(". .", ".")
            .replace("..", ".")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}
pub fn prepare_spoken_text(text: &str, max_chars: Option<usize>) -> String {
    let mut result = strip_nonspoken_blocks(text);
    for f in [
        strip_markdown_for_tts,
        normalize_symbols_for_tts,
        prune_identifier_tokens_for_tts,
        smooth_whitespace_for_tts,
        flatten_newlines_for_payload,
    ] {
        result = f(&result);
    }
    if let Some(n) = max_chars.filter(|v| *v > 0) {
        if let Some((i, _)) = result.char_indices().nth(n) {
            result.truncate(i);
        }
    }
    result.trim_end().into()
}
crate::native::patterns::compiled!(MD_CODE_BLOCK_PATTERN, r#"```[\s\S]*?```"#);

crate::native::patterns::compiled!(MD_LINK_PATTERN, r#"\[([^\]]+)\]\((?:[^()]|\([^)]*\))*\)"#);

crate::native::patterns::compiled!(MD_IMAGE_PATTERN, r#"!\[([^\]]*)\]\((?:[^()]|\([^)]*\))*\)"#);

crate::native::patterns::compiled!(MD_INLINE_CODE_PATTERN, r#"`([^`]+)`"#);

crate::native::patterns::compiled!(MD_BOLD_PATTERN, r#"(?s)\*\*(.+?)\*\*"#);

crate::native::patterns::compiled!(MD_UNDERSCORE_BOLD_PATTERN, r#"(?s)__(.+?)__"#);

crate::native::patterns::compiled!(MD_STRIKE_PATTERN, r#"(?s)~~(.+?)~~"#);

crate::native::patterns::compiled!(
    MD_HEADING_LINE_PATTERN,
    r#"(?m)^[ \t]{0,3}#{1,6}[ \t]+(.+?)[ \t]*#*[ \t]*$"#
);

crate::native::patterns::compiled!(MD_BLOCKQUOTE_PATTERN, r#"(?m)^\s*>\s?"#);

crate::native::patterns::compiled!(MD_LIST_ITEM_PATTERN, r#"(?m)^\s*(?:[-*+]|\d+[.)])\s+"#);

crate::native::patterns::compiled!(MD_HR_PATTERN, r#"(?m)^\s*[-*_]{3,}\s*$"#);

crate::native::patterns::compiled!(MD_TABLE_PIPE_PATTERN, r#"\s*\|\s*"#);

crate::native::patterns::compiled!(URL_PATTERN, r#"https?://\S+"#);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_order() {
        assert_eq!(
            prepare_spoken_text("<think>private</think>**10°C** &amp; 5%", None),
            "10 degrees Celsius and 5 percent"
        );
        assert_eq!(
            prepare_spoken_text("# 気温\n−2–5°C", None),
            "気温, -2 to 5 degrees Celsius."
        );
        assert_eq!(
            prepare_spoken_text("[本文](https://example.org) file.txt", Some(1)),
            "本"
        );
    }
}
