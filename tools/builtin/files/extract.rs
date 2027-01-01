//! In-memory document rendering. No OCR upload, macro execution, dynamic loader or external tool.
use serde_json::Value;
pub const MAX_DOCUMENT_BYTES: usize = 50 * 1024 * 1024;
pub const EXTRACTABLE_EXTENSIONS: &[&str] = &["ipynb", "docx", "xlsx", "db", "sqlite", "sqlite3"];
pub const ANYDOC_EXTENSIONS: &[&str] = &[
    "doc", "docm", "ppt", "pps", "pot", "pptx", "pptm", "ppsx", "ppsm", "xls", "xlsm", "xlsb",
    "odt", "ods", "odp", "rtf", "epub", "pdf",
];
fn extension(path: &str) -> String {
    path.rsplit_once('.')
        .map(|v| v.1.to_ascii_lowercase())
        .unwrap_or_default()
}
pub fn is_extractable_document(path: &str) -> bool {
    let ext = extension(path);
    EXTRACTABLE_EXTENSIONS.contains(&ext.as_str()) || ANYDOC_EXTENSIONS.contains(&ext.as_str())
}
fn source(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}
fn clean(text: &str) -> String {
    let mut s = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || c == '\x1b' && chars.next() == Some('\\') {
                            break;
                        }
                    }
                }
                _ => (),
            }
        } else {
            s.push(c);
        }
    }
    s.replace("\r\n", "\n")
        .split('\n')
        .map(|s| s.rsplit('\r').find(|s| !s.is_empty()).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}
fn output(v: &Value) -> String {
    let get = |name: &str| v[name].as_str().unwrap_or("");
    match get("output_type") {
        "stream" => clean(&source(&v["text"])),
        "error" | "pyerr" => {
            let lines = v["traceback"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "{}\n{}",
                format!("Error: {}: {}", get("ename"), get("evalue")).trim_end_matches([':', ' ']),
                clean(&lines)
            )
            .trim_end()
            .into()
        }
        "execute_result" | "display_data" | "pyout" => {
            let data = if v["data"].is_object() { &v["data"] } else { v };
            if data
                .get("application/vnd.jupyter.widget-view+json")
                .is_some()
            {
                return "[interactive widget — omitted]".into();
            }
            for key in ["text/plain", "text/markdown", "text"] {
                let body = clean(&source(&data[key]));
                if !body.trim().is_empty() {
                    return body;
                }
            }
            for (k, v) in data.as_object().into_iter().flatten() {
                if k.starts_with("image/") || matches!(k.as_str(), "png" | "jpeg" | "svg") {
                    let bytes: String = source(v)
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || "+/=".contains(*c))
                        .collect();
                    let size = (bytes.len() * 3 / 4).saturating_sub(
                        bytes
                            .chars()
                            .rev()
                            .take(2)
                            .take_while(|c| *c == '=')
                            .count(),
                    );
                    let size = if size >= 1024 {
                        format!("{} KB", (size as f64 / 1024.0).round_ties_even())
                    } else {
                        format!("{size} B")
                    };
                    let mime = match k.as_str() {
                        "png" => "image/png",
                        "jpeg" => "image/jpeg",
                        "svg" => "image/svg+xml",
                        s => s,
                    };
                    return format!("[{mime} output — {size}, omitted]");
                }
            }
            if let Some(v) = data.get("text/html").or_else(|| data.get("html")) {
                return format!(
                    "[text/html output — {} chars, omitted]",
                    source(v).chars().count()
                );
            }
            "[unknown output — omitted]".into()
        }
        _ => String::new(),
    }
}
pub fn extract_notebook(data: &[u8]) -> Result<String, &'static str> {
    if data.len() > MAX_DOCUMENT_BYTES {
        return Err("document too large");
    }
    let nb: Value = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
        .map_err(|_| "invalid notebook")?;
    let cells: Vec<_> = if let Some(a) = nb["cells"].as_array() {
        a.iter().collect()
    } else {
        nb["worksheets"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|v| v["cells"].as_array().into_iter().flatten())
            .collect()
    };
    let mut counts = [0usize; 3];
    let mut out = String::new();
    for cell in cells {
        let (i, name) = match cell["cell_type"].as_str() {
            Some("markdown") => (0, "Markdown"),
            Some("code") => (1, "Code"),
            Some("raw") => (2, "Raw"),
            _ => continue,
        };
        counts[i] += 1;
        let n = counts[i];
        let suffix = if i == 2 {
            String::new()
        } else {
            format!(" {n}")
        };
        out.push_str(&format!(
            "# ── {name} cell{suffix} ──\n{}\n\n",
            source(&cell["source"]).trim_end_matches('\n')
        ));
        if i == 1 {
            let s = cell["outputs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(output)
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !s.is_empty() {
                let mut rendered: String = s.chars().take(20_000).collect();
                if rendered.len() < s.len() {
                    rendered.push_str(&format!(
                        "\n[… {} chars omitted]",
                        s.chars().count() - 20_000
                    ));
                }
                out.push_str(&format!(
                    "# ── Output (cell {n}) ──\n{}\n\n",
                    rendered.trim_end_matches('\n')
                ));
            }
        }
        if out.len() > MAX_DOCUMENT_BYTES {
            return Err("extracted content too large");
        }
    }
    if out.is_empty() {
        return Err("no readable cells");
    }
    Ok(format!("{}\n", out.trim_end_matches('\n')))
}
pub fn pdf_gap_map(pages: &[String]) -> Vec<(usize, usize, String)> {
    let mut out: Vec<(usize, usize, String)> = vec![];
    let mut previous = String::new();
    let mut empty = 0;
    for (i, page) in pages.iter().enumerate() {
        if page.trim().chars().count() >= 20 {
            previous = page
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect();
            continue;
        }
        empty += 1;
        if let Some(last) = out.last_mut().filter(|p| p.1 == i) {
            last.1 += 1;
        } else {
            out.push((i + 1, i + 1, previous.clone()));
        }
    }
    if empty < 2 || empty < 10 && empty * 5 < pages.len() {
        out.clear();
    }
    out
}
pub fn col_index(reference: &str) -> Option<usize> {
    let mut n = 0;
    for b in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        n = n * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1);
        if n > 16384 {
            return None;
        }
    }
    n.checked_sub(1)
}
pub trait LocalDecoder {
    fn decode(
        &self,
        extension: &str,
        bytes: &[u8],
        max_bytes: usize,
    ) -> Result<String, &'static str>;
}
pub fn extract_document_bytes(
    path: &str,
    data: &[u8],
    host: Option<&dyn LocalDecoder>,
) -> Result<String, &'static str> {
    if !is_extractable_document(path) || data.len() > MAX_DOCUMENT_BYTES {
        return Err("unsupported or oversized document");
    }
    let ext = extension(path);
    if ext == "ipynb" {
        return extract_notebook(data);
    }
    if super::binary::is_sqlite_database(path) && !data.starts_with(b"SQLite format 3\0") {
        return Err("invalid SQLite header");
    }
    let text =
        host.ok_or("approved local decoder required")?
            .decode(&ext, data, MAX_DOCUMENT_BYTES)?;
    if text.trim().is_empty() || text.len() > MAX_DOCUMENT_BYTES {
        return Err("empty or oversized extraction");
    }
    Ok(text)
}

crate::native::failure::named! {
    ExtractionError: ["Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Output {
        data,
        ename => "",
        evalue => "",
        output_type,
        traceback,
    }
}

pub const MAX_ANYDOC_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_XLSX_COLS: usize = 16_384;
pub const MAX_XLSX_GRID_CELLS: usize = 20_000_000;
pub const ANYDOC_RETRY_SECONDS: f64 = 300.0;
pub const PDF_EMPTY_PAGE_CHARS: usize = 20;
pub const PDF_PAGE_SCAN_TIMEOUT: f64 = 20.0;
pub const PDF_GAP_MAP_MAX_ENTRIES: usize = 20;
pub const GAP_CONTEXT_CHARS: usize = 60;
pub const MAX_OUTPUT_CHARS: usize = 20_000;
pub const SQLITE_PREVIEW_ROWS: usize = 5;
pub const SQLITE_MAX_TABLES: usize = 200;
pub const SQLITE_CELL_CHARS: usize = 80;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        hosted_ocr,
    }
}

crate::native::inputs::required! {
    Output {
        text,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cell {
        cell_type,
        outputs,
        source => "",
        t => "",
    }
    Nb {
        cells,
        worksheets => [],
    }
    Rel {
        target ["Target"] => "",
    }
    Sheet {
        name => "Sheet",
        state => "visible",
    }
    Ws {
        cells => [],
    }
}

crate::native::inputs::checks! {
    Section {
        hosted_ocr_is_false ["hosted_ocr"] eq => false,
    }
}
