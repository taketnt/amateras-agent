//! Content security headers for trusted, server-rendered Webapp entry pages.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn script_hash(script: &str) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digest = Sha256::digest(script.as_bytes());
    let mut encoded = String::with_capacity(44);
    for chunk in digest.chunks(3) {
        let word = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or_default()) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or_default());
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            encoded.push(if i > chunk.len() {
                '='
            } else {
                ABC[((word >> shift) & 63) as usize] as char
            });
        }
    }
    format!("'sha256-{encoded}'")
}

fn tag_end(input: &str) -> Option<usize> {
    let mut quote = None;
    for (i, b) in input.bytes().enumerate() {
        match quote {
            Some(mark) if b == mark => quote = None,
            Some(_) => (),
            None if b == b'\'' || b == b'"' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => (),
        }
    }
    None
}

fn has_src(mut attrs: &str) -> bool {
    loop {
        attrs = attrs.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if attrs.is_empty() {
            return false;
        }
        let end = attrs
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '/'))
            .unwrap_or(attrs.len());
        if end == 0 || &attrs[..end] == "src" {
            return true;
        }
        attrs = attrs[end..].trim_start();
        if let Some(rest) = attrs.strip_prefix('=') {
            attrs = rest.trim_start();
            if let Some(quote @ ('"' | '\'')) = attrs.chars().next() {
                let Some((_, tail)) = attrs[1..].split_once(quote) else {
                    return true;
                };
                attrs = tail;
            } else {
                let end = attrs
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(attrs.len());
                attrs = &attrs[end..];
            }
        }
    }
}

/// Scan trusted build HTML only. Keep the original script bytes, including entities
/// and line endings. Ignore URI-backed scripts and markup in comments or raw text.
pub fn script_hashes(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    let mut hashes = Vec::new();
    while let Some(index) = lower[cursor..].find('<') {
        let start = cursor + index;
        if lower[start..].starts_with("<!--") {
            let Some(end) = lower[start + 4..].find("-->") else {
                break;
            };
            cursor = start + 4 + end + 3;
            continue;
        }
        let rest = &lower[start + 1..];
        let Some(end) = tag_end(rest) else { break };
        cursor = start + end + 2;
        let tag = &rest[..end];
        let name_end = tag
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(tag.len());
        let name = &tag[..name_end];
        if !matches!(
            name,
            "script" | "style" | "textarea" | "title" | "iframe" | "xmp"
        ) {
            continue;
        }
        let closing = format!("</{name}");
        let Some(offset) = lower[cursor..]
            .match_indices(&closing)
            .find_map(|(offset, _)| {
                lower[cursor + offset + closing.len()..]
                    .starts_with(|c: char| c == '>' || c.is_ascii_whitespace())
                    .then_some(offset)
            })
        else {
            break;
        };
        let close = cursor + offset;
        let Some(tail) = lower[close..].find('>') else {
            break;
        };
        if name == "script" && !has_src(&tag[name_end..]) {
            hashes.push(script_hash(&html[cursor..close]));
        }
        cursor = close + tail + 1;
    }
    hashes
}

pub fn page_headers(
    surface: &str,
    html: &str,
    mut headers: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    if surface != "webapp" {
        return headers;
    }
    let hashes = script_hashes(html).join(" ");
    let scripts = format!("script-src 'self' blob: 'wasm-unsafe-eval' {hashes}");
    let policy = [
        "default-src 'none'",
        scripts.as_str(),
        "script-src-attr 'none'",
        "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com",
        "font-src 'self' data: https://fonts.gstatic.com",
        "connect-src * ws: wss: data: blob:",
        "img-src 'self' data: blob: https: http:",
        "media-src * data: blob:",
        "worker-src 'self' blob:",
        "frame-src 'self' blob: data: https: http:",
        "manifest-src 'self'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ]
    .join("; ");
    headers.retain(|key, _| {
        !key.eq_ignore_ascii_case("content-security-policy")
            && !key.eq_ignore_ascii_case("x-content-type-options")
    });
    headers.insert("Content-Security-Policy".into(), policy);
    headers.insert("X-Content-Type-Options".into(), "nosniff".into());
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_only_inline_scripts_in_trusted_html() {
        let html = r#"<!-- <script>one</script> --><script SRC='x'>two</script><SCRIPT data-note="src > a">abc</SCRIPT>"#;
        assert_eq!(
            script_hashes(html),
            ["'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='"]
        );
        assert_ne!(
            script_hashes("<script>a&amp;b</script>"),
            script_hashes("<script>a&b</script>")
        );
    }

    #[test]
    fn only_webapp_html_receives_headers() {
        assert!(page_headers("serve", "", BTreeMap::new()).is_empty());
        let headers = page_headers("webapp", "", BTreeMap::new());
        assert_eq!(headers["X-Content-Type-Options"], "nosniff");
        assert!(headers["Content-Security-Policy"].contains("frame-ancestors 'none'"));
    }
}
