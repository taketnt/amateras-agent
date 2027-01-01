//! Compact diagnostics for tool output. Language server fields are untrusted.
use serde_json::Value;
pub const SEVERITY_NAMES: [&str; 4] = ["ERROR", "WARN", "INFO", "HINT"];
pub const DEFAULT_SEVERITIES: &[u64] = &[1];
pub const MAX_PER_FILE: usize = 20;
pub const MAX_TOTAL_CHARS: usize = 4000;
pub const MAX_MESSAGE_CHARS: usize = 300;
pub const MAX_SOURCE_CHARS: usize = 80;
pub const MAX_CODE_CHARS: usize = 80;
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn sanitize_field(v: &Value, limit: usize) -> String {
    if v.is_null() {
        return String::new();
    }
    let raw = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    let clean=raw.replace(['\n','\r']," ").chars().filter(|&c|c==' '||
        !(c.is_control()||c.is_whitespace()||matches!(c,'\u{ad}'|'\u{61c}'|'\u{180e}'|'\u{200b}'..='\u{200f}'|
        '\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{e000}'..='\u{f8ff}'|'\u{e0000}'..='\u{e007f}'))).collect::<String>();
    escape(&clean.trim().chars().take(limit).collect::<String>())
}
fn severity(d: &Value) -> u64 {
    d["severity"].as_u64().unwrap_or(1).max(1)
}
pub fn format_diagnostic(d: &Value) -> String {
    let level = SEVERITY_NAMES
        .get((severity(d) - 1) as usize)
        .copied()
        .unwrap_or("ERROR");
    let start = &d["range"]["start"];
    let pos = |k: &str| {
        start[k]
            .as_u64()
            .or_else(|| start[k].as_str()?.parse().ok())
            .unwrap_or_default()
            .saturating_add(1)
    };
    let msg = sanitize_field(&d["message"], MAX_MESSAGE_CHARS);
    let code = sanitize_field(&d["code"], MAX_CODE_CHARS);
    let source = sanitize_field(&d["source"], MAX_SOURCE_CHARS);
    let mut out = format!("{level} [{}:{}] {msg}", pos("line"), pos("character"));
    if !code.is_empty() {
        out.push_str(&format!(" [{code}]"));
    }
    if !source.is_empty() {
        out.push_str(&format!(" ({source})"));
    }
    out
}
pub fn report_for_file(path: &str, diags: &[Value]) -> String {
    report_for_file_with(path, diags, DEFAULT_SEVERITIES, MAX_PER_FILE)
}
pub fn report_for_file_with(path: &str, diags: &[Value], levels: &[u64], limit: usize) -> String {
    let mut filtered = diags.iter().filter(|d| levels.contains(&severity(d)));
    let mut body = filtered
        .by_ref()
        .take(limit)
        .map(format_diagnostic)
        .collect::<Vec<_>>()
        .join("\n");
    let left = filtered.count();
    if left > 0 {
        body.push_str(&format!("\n... and {left} more"));
    }
    if body.is_empty() {
        return String::new();
    }
    let safe = escape(path).replace('"', "&quot;").replace('\'', "&#x27;");
    format!("<diagnostics file=\"{safe}\">\n{body}\n</diagnostics>")
}
pub fn truncate(s: &str, limit: usize) -> String {
    let total = s.chars().count();
    if total <= limit {
        return s.into();
    }
    fn commas(n: usize) -> String {
        let s = n.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        out
    }
    let marker = |omitted| {
        format!("⟪AMATERAS-CONTEXT-COMPRESSION: {} of {} chars omitted here by Amateras's context compressor.⟫",commas(omitted),commas(total))
    };
    let room = limit.saturating_sub(marker(total).chars().count());
    let kept = s.chars().take(room).collect::<String>();
    let kept = kept.trim_end();
    format!("{kept}{}", marker(total - kept.chars().count()))
}

crate::native::inputs::fields! {
    @module option_inputs;
    Start {
        character => 0,
        line => 0,
    }
}
