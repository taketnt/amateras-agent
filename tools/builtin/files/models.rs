use serde_json::{json, Value};
pub const DEFAULT_READ_OFFSET: usize = 1;
pub const DEFAULT_READ_LIMIT: usize = 2000;
pub const DEFAULT_SEARCH_OFFSET: usize = 0;
pub const DEFAULT_SEARCH_LIMIT: usize = 50;
pub const DIR_LISTING_MAX_ENTRIES: usize = 500;
fn integer(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().map(|n| n as i64))
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_bool().map(i64::from))
}
pub fn normalize_read_pagination(offset: &Value, limit: &Value, max: usize) -> (usize, usize) {
    (
        integer(offset).unwrap_or(1).max(1) as usize,
        (integer(limit).unwrap_or(2000).max(1) as usize).min(max.max(1)),
    )
}
pub fn normalize_search_pagination(offset: &Value, limit: &Value) -> (usize, usize) {
    (
        integer(offset).unwrap_or(0).max(0) as usize,
        integer(limit).unwrap_or(50).max(1) as usize,
    )
}
pub fn tail_request(offset: &Value, limit: usize) -> (Option<usize>, usize) {
    let n = integer(offset)
        .filter(|i| *i < 0)
        .map(|i| i.unsigned_abs() as usize);
    (n, n.unwrap_or(limit).min(limit))
}
pub fn tail_start(total: usize, lines: Option<usize>, offset: usize) -> usize {
    lines.map_or(offset, |n| total.saturating_sub(n) + 1)
}
pub fn tail_start_byte(data: &[u8], lines: usize) -> usize {
    if lines == 0 {
        return data.len();
    }
    data.strip_suffix(b"\n")
        .unwrap_or(data)
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, b)| **b == b'\n')
        .nth(lines - 1)
        .map_or(0, |(i, _)| i + 1)
}
pub fn skip_dense_prefix(data: &[u8], remaining: usize) -> usize {
    if remaining == 0 || data.iter().take(4096).filter(|b| **b == b'\n').count() < 8 {
        return 0;
    }
    let n = data.iter().filter(|b| **b == b'\n').count();
    if n < remaining {
        n
    } else {
        0
    }
}
pub fn gutter(line: &str) -> Option<&str> {
    let (n, text) = line.split_once('|')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(text)
}
pub fn cell_read_fields(
    content: &str,
    programmatic: bool,
    offset: usize,
    limit: usize,
    total: usize,
) -> Value {
    let mut v = json!({});
    if programmatic {
        v["text"] = json!(content
            .split_inclusive('\n')
            .map(|s| gutter(s).unwrap_or(s))
            .collect::<String>());
        if offset.saturating_add(limit) <= total {
            v["next_offset"] = json!(offset + limit);
        }
    }
    v
}
pub fn count_conflict_blocks(text: &str) -> usize {
    let count = |marker: &str| {
        text.lines()
            .filter_map(|s| gutter(s.trim_start()))
            .filter(|s| s.starts_with(marker))
            .count()
    };
    count("<<<<<<< ").min(count(">>>>>>> "))
}
pub fn detect_line_ending(s: &str) -> Option<&'static str> {
    let head: String = s.chars().take(4096).collect();
    if head.contains("\r\n") {
        Some("\r\n")
    } else if head.contains('\n') {
        Some("\n")
    } else {
        None
    }
}
pub fn normalize_line_endings(text: &str, target: &str) -> String {
    if !matches!(target, "\n" | "\r\n") {
        return text.into();
    }
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', target)
}
pub fn filename_match_key(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '‘' | '’' => '\'',
            '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => ' ',
            _ => c,
        })
        .collect()
}
pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}
pub fn has_bom(s: &str) -> bool {
    s.starts_with('\u{feff}')
}
pub fn ending_of_line_at(s: &str, i: usize) -> &'static str {
    let tail = s.get(i..).unwrap_or("");
    if let Some((line, _)) = tail.split_once('\n') {
        if line.ends_with('\r') {
            "\r\n"
        } else {
            "\n"
        }
    } else {
        detect_line_ending(s).unwrap_or("\n")
    }
}
pub fn with_local_line_endings(old: &str, new: &str, default: &str) -> String {
    let lf = normalize_line_endings(new, "\n");
    let mut prev = old.split_inclusive('\n');
    let mut out = String::new();
    for line in lf.split_inclusive('\n') {
        let original = prev.next().unwrap_or("");
        if let Some(body) = line.strip_suffix('\n') {
            out.push_str(body);
            out.push_str(if original.ends_with("\r\n") {
                "\r\n"
            } else if original.ends_with('\n') {
                "\n"
            } else {
                default
            });
        } else {
            out.push_str(line);
        }
    }
    out
}
#[derive(Default)]
pub struct SearchResult {
    pub matches: Vec<(String, usize, String)>,
    pub files: Vec<String>,
    pub counts: std::collections::BTreeMap<String, usize>,
    pub total_count: usize,
    pub truncated: bool,
    pub warning: Option<String>,
    pub limit_reason: Option<String>,
    pub complete: Option<String>,
    pub next_offset: Option<usize>,
}
impl SearchResult {
    pub fn to_dict(&self, densify: bool) -> Value {
        let mut v = json!({"total_count":self.total_count});
        if densify && self.matches.len() >= 5 {
            let mut lines = vec![];
            let mut previous = None;
            for (path, n, s) in &self.matches {
                if previous != Some(path) {
                    lines.push(path.clone());
                    previous = Some(path);
                }
                lines.push(format!("  {n}: {}", s.trim_end()));
            }
            v["matches_format"]=json!("path-grouped: each file path on its own line, followed by indented '<line>: <content>' rows for matches in that file");
            v["matches_text"] = json!(lines.join("\n"));
        } else if !self.matches.is_empty() {
            v["matches"] = Value::Array(
                self.matches
                    .iter()
                    .map(|(p, n, s)| json!({"path":p,"line":n,"content":s}))
                    .collect(),
            );
        }
        if !self.files.is_empty() {
            v["files"] = json!(self.files);
        }
        if !self.counts.is_empty() {
            v["counts"] = json!(self.counts);
        }
        if self.truncated {
            v["truncated"] = json!(true);
            v["total_count_is_lower_bound"] = json!(true);
        }
        if let Some(reason) = &self.limit_reason {
            v["limit_reason"] = json!(reason);
            v["_hint"] =
                json!("Narrow the path, pattern or file_glob to stay within the search budget.");
        } else if let Some(next) = self.next_offset {
            v["_hint"] = json!(format!("Results truncated. Use offset={next} to see more, or narrow with a more specific pattern or file_glob."));
        }
        if let Some(note) = &self.complete {
            v["complete"] = json!(note);
        }
        if let Some(w) = &self.warning {
            v["warning"] = json!(w);
        }
        v
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ReadResult {
        content: String => "",
        total_lines: i64 => 0,
        file_size: i64 => 0,
        truncated: bool => false,
        truncated_lines: Option<bool> => null,
        hint: Option<String> => null,
        is_binary: bool => false,
        is_image: bool => false,
        base64_content: Option<String> => null,
        mime_type: Option<String> => null,
        dimensions: Option<String> => null,
        error: Option<String> => null,
        not_found: bool => false,
        similar_files: Vec<String> => [],
        _snapshot: Option<Vec<serde_json::Value>> => null,
        _tail_offset: Option<i64> => null,
        _content_sha256: Option<String> => null,
        _too_large: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct WriteResult {
        bytes_written: i64 => 0,
        dirs_created: bool => false,
        verified: Option<bool> => null,
        _content_sha256: Option<String> => null,
        lint: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
        lsp_diagnostics: Option<String> => null,
        error: Option<String> => null,
        warning: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct SearchMatch {
        path: String,
        line_number: i64,
        content: String,
        mtime: f64 => 0.0,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct LintResult {
        success: bool => true,
        skipped: bool => false,
        output: String => "",
        message: String => "",
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ExecuteResult {
        stdout: String => "",
        exit_code: i64 => 0,
        cwd_error: String => "",
    }
}

crate::native::patterns::compiled!(OSC_SEQUENCE_PATTERN, r#"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)"#);

crate::native::patterns::compiled!(CONFLICT_OPEN_PATTERN, r#"(?m)^\s*\d+\|<<<<<<< "#);

crate::native::patterns::compiled!(CONFLICT_CLOSE_PATTERN, r#"(?m)^\s*\d+\|>>>>>>> "#);

crate::native::patterns::compiled!(LF_LINE_PATTERN, r#"[^\n]*\n|[^\n]+"#);

crate::native::patterns::compiled!(GUTTER_PATTERN, r#"(?m)^\d+\|"#);

pub const LINE_MATCH_LIMIT: usize = 20_000;

crate::native::inputs::required! {
    Item {
        mtime,
        name,
        size,
        target,
        type_field ["type"],
    }
}

crate::native::inputs::assign! {
    Fields {
        set_next_offset ["next_offset"],
    }
    Item {
        set_target ["target"],
    }
    Result {
        set_counts ["counts"],
        set_entries ["entries"],
        set_files ["files"],
        set_hint ["hint"],
        set_matches ["matches"],
        set_matches_format ["matches_format"],
        set_matches_text ["matches_text"],
        set_message ["message"],
        set_no_change ["no_change"] => true,
        set_note ["note"],
        set_total_count_is_lower_bound ["total_count_is_lower_bound"] => true,
        set_truncated ["truncated"] => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tail_and_crlf() {
        assert_eq!(tail_start_byte(b"a\nb\n", 1), 2);
        assert_eq!(tail_start_byte(b"a\nb", 1), 2);
        assert_eq!(
            with_local_line_endings("a\nb\r\n", "x\ny\n", "\n"),
            "x\ny\r\n"
        );
    }
}
