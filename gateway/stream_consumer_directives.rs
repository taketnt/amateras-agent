//! Display-only treatment of attachment directives. No URL is fetched.
const FLAGS: [&str; 2] = ["[[audio_as_voice]]", "[[as_document]]"];
fn web(url: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://"))
        && !url.contains(char::is_whitespace)
        && !url.ends_with("://")
}
fn html_image(text: &str) -> Option<(&str, usize)> {
    let alt = text.strip_prefix("<img")?;
    if !alt.starts_with(char::is_whitespace) {
        return None;
    }
    let (raw, rest) = alt.trim_start().strip_prefix("src=")?.split_once('>')?;
    let url = source_url(raw)?;
    if !web(url) || url.contains(['\'', '"', '<']) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("</img>").unwrap_or(rest);
    Some((url, text.len() - rest.len()))
}

fn source_url(raw: &str) -> Option<&str> {
    let raw = raw.strip_prefix(['\'', '"']).unwrap_or(raw);
    let end = raw
        .find(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>'))
        .unwrap_or(raw.len());
    let (url, tail) = raw.split_at(end);
    let suffix = tail.strip_prefix(['\'', '"']).unwrap_or(tail).trim_start();
    matches!(suffix, "" | "/").then_some(url)
}

fn image_len(text: &str, html_urls: &std::collections::HashSet<&str>) -> Option<usize> {
    if let Some(alt) = text.strip_prefix("![") {
        let (_, tail) = alt.split_once(']')?;
        let (url, rest) = tail.strip_prefix('(')?.split_once(')')?;
        let lower = url.to_ascii_lowercase();
        let deliverable = html_urls.contains(url)
            || [
                ".png",
                ".jpg",
                ".jpeg",
                ".gif",
                ".webp",
                "fal.media",
                "fal-cdn",
                "replicate.delivery",
            ]
            .iter()
            .any(|m| lower.contains(m));
        return (web(url) && deliverable).then_some(text.len() - rest.len());
    }
    html_image(text).map(|(_, len)| len)
}
pub fn strip_image_tags_for_display(text: &str) -> String {
    let html_urls = text
        .match_indices("<img")
        .filter_map(|(i, _)| html_image(&text[i..]).map(|(url, _)| url))
        .collect();
    let mut rest = text;
    let mut out = String::new();
    while let Some(pos) = rest.find(['!', '<']) {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if let Some(len) = image_len(rest, &html_urls) {
            rest = &rest[len..];
            for _ in 0..2 {
                rest = rest
                    .strip_prefix("\r\n")
                    .or_else(|| rest.strip_prefix('\n'))
                    .unwrap_or(rest);
            }
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}
fn path_prefix(s: &str) -> bool {
    s.starts_with(['\x60', '"', '\'', '~', '/', '\\'])
        || (s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && (s.len() == 1 || s.as_bytes().get(1) == Some(&b':')))
}
pub fn has_pending_media_directive(cleaned: &str) -> bool {
    let line = cleaned.rsplit('\n').next().unwrap_or_default();
    let upper = line.to_ascii_uppercase();
    if upper.match_indices("MEDIA:").any(|(i, _)| {
        let tail = line[i + 6..].trim_start();
        tail.is_empty() || path_prefix(tail)
    }) {
        return true;
    }
    for n in 1..=5 {
        if let Some(start) = upper.strip_suffix(&"MEDIA"[..n]) {
            if !start
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            {
                return true;
            }
        }
    }
    if FLAGS
        .iter()
        .any(|flag| (1..flag.len()).any(|n| line.ends_with(&flag[..n])))
    {
        return true;
    }
    if let Some((_, tail)) = cleaned.rsplit_once("![") {
        match tail.split_once(']') {
            None => return true,
            Some((_, r))
                if r.is_empty()
                    || (r.starts_with('(')
                        && !r.contains(')')
                        && !r.contains(char::is_whitespace)) =>
            {
                return true
            }
            _ => (),
        }
    }
    if let Some((_, tail)) = cleaned.rsplit_once('<') {
        if "img".starts_with(tail) || "/img".starts_with(tail) {
            return true;
        }
        if let Some(rest) = tail
            .strip_prefix("img")
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            let rest = rest.trim_start();
            if "src=".starts_with(rest) || rest.strip_prefix("src=").and_then(source_url).is_some()
            {
                return true;
            }
        }
    }
    line.strip_suffix('!').is_some_and(|start| {
        !start
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || ")]\"'”’!?.*_~\x60".contains(c))
    })
}
pub fn display_text(text: &str) -> String {
    let mut cleaned = strip_image_tags_for_display(text);
    for flag in FLAGS {
        cleaned = cleaned.replace(flag, "");
    }
    let mut out = String::new();
    for line in cleaned.split_inclusive('\n') {
        let mut rest = line;
        while let Some(i) = rest.to_ascii_uppercase().find("MEDIA:") {
            let tail = rest[i + 6..].trim_start_matches([' ', '\t']);
            if !path_prefix(tail) {
                out.push_str(&rest[..i + 6]);
                rest = &rest[i + 6..];
                continue;
            }
            out.push_str(&rest[..i]);
            rest = match tail.chars().next() {
                Some(q @ ('\x60' | '\'' | '"')) => tail[1..].split_once(q).map_or("", |(_, r)| r),
                _ => tail
                    .find(char::is_whitespace)
                    .map_or("", |end| &tail[end..]),
            };
        }
        out.push_str(rest);
    }
    out
}

#[test]
fn display_keeps_unextracted_links_and_preserves_prefix() {
    let keep = "abc ![ref](https://example.invalid/page)";
    assert_eq!(strip_image_tags_for_display(keep), keep);
    let image = "![alt\nline](https://example.invalid/x.JPG?q=1)";
    for i in 1..image.len() {
        assert!(has_pending_media_directive(&format!("hi {}", &image[..i])));
    }
    assert_eq!(
        strip_image_tags_for_display(&format!("hi {image}\r\n\n\nend")),
        "hi \nend"
    );
    assert_eq!(
        strip_image_tags_for_display("A<img src='https://example.invalid/p' />  B"),
        "AB"
    );
    assert!(!has_pending_media_directive("<img src=\"some text"));
    for s in [
        "[[as_doc",
        "[[audio_as_voice]",
        "MEDIA: C:",
        "<img src='https://x'/",
        "</im",
    ] {
        assert!(has_pending_media_directive(s), "{s}");
    }
}
