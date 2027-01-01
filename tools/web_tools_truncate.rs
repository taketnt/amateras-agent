//! Local deterministic cleanup and character windows. No model or filesystem access.
use serde_json::{json, Value};
pub const DEFAULT_EXTRACT_CHAR_LIMIT: usize = 15_000;
pub const MAX_STORED_TEXT_CHARS: usize = 2_000_000;
pub fn effective_char_limit(value: Option<i64>, configured: Option<i64>) -> usize {
    value
        .or(configured)
        .unwrap_or(DEFAULT_EXTRACT_CHAR_LIMIT as i64)
        .clamp(2000, 500_000) as usize
}
pub fn convert_base64_images_to_links(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut start = 0;
    for (i, _) in lower.match_indices("data:image/") {
        if i < start {
            continue;
        }
        let mime = &lower[i + 11..];
        let Some(sep) =
            mime.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.' | '_'))
        else {
            continue;
        };
        if !mime[sep..].starts_with(";base64,") {
            continue;
        }
        let first = i + 11 + sep + 8;
        let before = &text[start..i];
        let open = before.trim_end().strip_suffix('(');
        let valid = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
        let mut end = first;
        while end < text.len() && valid(text.as_bytes()[end]) {
            end += 1;
        }
        if let Some(prefix) = open {
            let mut last = end;
            while last < text.len()
                && (valid(text.as_bytes()[last]) || text.as_bytes()[last].is_ascii_whitespace())
            {
                last += 1;
            }
            if text.as_bytes().get(last) == Some(&b')') {
                let md = prefix
                    .strip_suffix(']')
                    .and_then(|s| s.rsplit_once("!["))
                    .filter(|(_, alt)| !alt.contains(']'));
                let (head, alt) = md.unwrap_or((prefix, ""));
                out.push_str(head);
                if alt.trim().is_empty() {
                    out.push_str("[IMAGE]")
                } else {
                    out.push_str("[IMAGE: ");
                    out.push_str(alt.trim());
                    out.push(']');
                }
                start = last + 1;
                continue;
            }
        }
        out.push_str(before);
        out.push_str("[IMAGE]");
        start = end;
    }
    out.push_str(&text[start..]);
    out
}
pub fn binary_payload_kind(text: &str) -> Option<&'static str> {
    let head: Vec<u8> = text
        .chars()
        .take(32)
        .filter_map(|c| u8::try_from(c as u32).ok())
        .filter(|b| *b != 0)
        .collect();
    let markers: &[(&[u8], &str)] = &[
        (b"SQLite format 3", "SQLite"),
        (b"PK\x03\x04", "ZIP"),
        (b"PK\x05\x06", "ZIP"),
        (b"PK\x07\x08", "ZIP"),
        (b"\x1f\x8b", "gzip"),
        (b"BZh", "bzip2"),
        (b"\xfd7zXZ", "xz"),
        (b"7z\xbc\xaf\x27\x1c", "7-Zip"),
        (b"\x7fELF", "ELF"),
        (b"\xcf\xfa\xed\xfe", "Mach-O"),
        (b"\xfe\xed\xfa\xcf", "Mach-O"),
        (b"\x89PNG", "PNG"),
        (b"\xff\xd8\xff", "JPEG"),
        (b"GIF87a", "GIF"),
        (b"GIF89a", "GIF"),
        (b"II*", "TIFF"),
        (b"MM*", "TIFF"),
        (b"fLaC", "FLAC"),
        (b"OggS", "Ogg"),
    ];
    markers
        .iter()
        .find_map(|(sig, name)| head.starts_with(sig).then_some(*name))
}
pub fn truncate_with_footer(
    content: &str,
    url: &str,
    limit: usize,
    mut store: impl FnMut(&str, &str) -> Option<String>,
) -> (String, bool) {
    let total = content.chars().count();
    let limit = limit.clamp(2000, 500_000);
    if total <= limit {
        return (content.into(), false);
    }
    let h = limit * 3 / 4;
    let t = limit - h;
    let mut head = &content[..content.char_indices().nth(h).unwrap().0];
    let mut tail = &content[content.char_indices().rev().nth(t - 1).unwrap().0..];
    if let Some((part, _)) = head.rsplit_once('\n') {
        if part.chars().count() > h / 2 {
            head = part;
        }
    }
    if let Some((part, rest)) = tail.split_once('\n') {
        if part.chars().count() * 2 < t {
            tail = rest;
        }
    }
    let mut out=format!("{head}\n\n[... middle omitted — see footer ...]\n\n{tail}\n\n──────── [TRUNCATED] ────────\nShowing {} chars (head) + {} chars (tail) of {total} total clean characters.\n",head.chars().count(),tail.chars().count());
    let stored = if total > MAX_STORED_TEXT_CHARS {
        let mut bounded: String = content.chars().take(MAX_STORED_TEXT_CHARS).collect();
        bounded.push_str("\n[Stored copy truncated]");
        store(url, &bounded)
    } else {
        store(url, content)
    };
    if let Some(path) =
        stored.filter(|p| !p.is_empty() && p.len() <= 512 && !p.chars().any(char::is_control))
    {
        let offset = head.matches('\n').count() + 2;
        out.push_str(&format!("Fetched text saved to {}. Read the omitted middle with read_file path={} offset={offset} limit=200.",path,json!(path)));
    } else {
        out.push_str(
            "Fetched text was not saved. Request a more specific URL for the omitted content.",
        )
    }
    out.push_str("\n─────────────────────────────");
    (out, true)
}
pub fn trim_result(
    row: &Value,
    limit: usize,
    store: impl FnMut(&str, &str) -> Option<String>,
) -> Value {
    let url = row["url"].as_str().unwrap_or("");
    let title = convert_base64_images_to_links(row["title"].as_str().unwrap_or(""));
    let mut result = json!({"url":url,"title":title,"content":"","error":row["error"]});
    if let Some(policy) = row.get("blocked_by_policy") {
        result["blocked_by_policy"] = policy.clone();
    }
    let raw = row["raw_content"]
        .as_str()
        .filter(|s| !s.is_empty() && row["error"].is_null())
        .or_else(|| row["content"].as_str())
        .unwrap_or("");
    if let Some(kind) = binary_payload_kind(raw) {
        result["error"] = json!(format!("URL returned binary content ({kind})"));
    } else {
        let clean = convert_base64_images_to_links(raw);
        let (mut text, _) = truncate_with_footer(&clean, url, limit, store);
        if row["metadata"]["truncated"] == true {
            text.push_str("\n[Provider text limited by byte budget]");
        }
        result["content"] = json!(text);
    }
    result
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        raw_content => "",
        url => "",
    }
}

crate::native::inputs::required! {
    DebugCallData {
        truncation_metrics,
    }
    Result {
        content,
    }
}

crate::native::inputs::assign! {
    Result {
        set_content ["content"],
        set_error ["error"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_error ["error"] truthy,
    }
}
