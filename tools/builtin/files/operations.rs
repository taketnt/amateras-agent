use super::{
    binary,
    extract::{self, LocalDecoder},
    guards, models,
    native::{digest, Workspace},
    state::FileLedger,
    tracking::Tracker,
};
use serde_json::{json, Value};
const SIGNATURES: &[(&[u8], &str)] = &[
    (b"\x89PNG\r\n\x1a\n", "PNG image data"),
    (b"\xff\xd8\xff", "JPEG image data"),
    (b"GIF87a", "GIF image data"),
    (b"GIF89a", "GIF image data"),
    (b"RIFF", "RIFF container (WAV/AVI/WebP family)"),
    (b"%PDF-", "PDF document"),
    (b"PK\x03\x04", "ZIP archive (also docx/xlsx/jar/apk)"),
    (b"PK\x05\x06", "ZIP archive (empty)"),
    (b"\x1f\x8b", "gzip compressed data"),
    (b"BZh", "bzip2 compressed data"),
    (b"\xfd7zXZ\x00", "xz compressed data"),
    (b"7z\xbc\xaf'\x1c", "7-Zip archive"),
    (b"\x7fELF", "ELF executable"),
    (b"MZ", "Windows PE executable"),
    (b"\xcf\xfa\xed\xfe", "Mach-O executable (64-bit)"),
    (b"\xca\xfe\xba\xbe", "Mach-O universal binary / Java class"),
    (b"SQLite format 3\x00", "SQLite database"),
    (b"OggS", "Ogg container"),
    (b"fLaC", "FLAC audio"),
    (b"ID3", "MP3 audio (ID3 tag)"),
    (b"\x00\x00\x00", "ISO media container (MP4/MOV family)"),
    (b"BM", "BMP image data"),
    (b"II*\x00", "TIFF image data (little-endian)"),
    (b"MM\x00*", "TIFF image data (big-endian)"),
];
pub fn identify_binary_bytes(sample: &[u8]) -> &'static str {
    for &(prefix, name) in SIGNATURES {
        if sample.starts_with(prefix)
            && (!name.starts_with("ISO media") || sample.get(4..8) == Some(b"ftyp"))
        {
            return name;
        }
    }
    "unknown binary"
}
pub fn describe_binary_file(sample: &[u8], size: usize) -> String {
    let size = if size >= 1048576 {
        format!("{:.1} MB", size as f64 / 1048576.0)
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{size} bytes")
    };
    format!(
        "Binary file ({}, {size}) — cannot display as text.",
        identify_binary_bytes(sample)
    )
}
pub fn is_likely_binary_bytes(data: &[u8]) -> bool {
    data.contains(&0) || std::str::from_utf8(data).is_err_and(|e| e.valid_up_to() + 3 < data.len())
}
fn utf16(data: &[u8]) -> Option<String> {
    if data.len() % 2 != 0 || data.len() < 2 {
        return None;
    }
    let le = if data.starts_with(&[255, 254]) {
        true
    } else if data.starts_with(&[254, 255]) {
        false
    } else {
        return None;
    };
    let words: Vec<_> = data[2..]
        .chunks_exact(2)
        .map(|p| {
            if le {
                u16::from_le_bytes([p[0], p[1]])
            } else {
                u16::from_be_bytes([p[0], p[1]])
            }
        })
        .collect();
    String::from_utf16(&words).ok()
}
pub(super) fn directory_listing(
    w: &Workspace,
    path: &str,
    allowed: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    let base = if path == "." { "" } else { path };
    let mut entries = vec![];
    let mut total = 0;
    let mut dirs = 0;
    let mut rows = vec![];
    let mut used = 0;
    for (name, meta) in w.entries(base).map_err(|_| "directory unavailable")? {
        let rel = if base.is_empty() {
            name.clone()
        } else {
            format!("{base}/{name}")
        };
        if !allowed(&rel) {
            continue;
        }
        total += 1;
        if meta.is_dir() {
            dirs += 1;
        }
        used += name.len() + 32;
        if entries.len() >= models::DIR_LISTING_MAX_ENTRIES || used > 100_000 {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or_default();
        rows.push(format!(
            "{:>10}  {mtime}  {name}{}",
            meta.len(),
            if meta.is_dir() { "/" } else { "" }
        ));
        entries.push(json!({"name":name,"type":if meta.is_dir(){"dir"}else{"file"},"size":meta.len(),"mtime":mtime}));
    }
    rows.insert(
        0,
        format!(
            "{path}: {total} entries ({dirs} dirs, {} other). size  mtime  name",
            total - dirs
        ),
    );
    Ok(
        json!({"path":path,"is_directory":true,"total_entries":total,"content":rows.join("\n"),"truncated":entries.len()<total,"entries":entries}),
    )
}
pub(super) fn read_file(
    w: &Workspace,
    (ledger, tracker): (&mut FileLedger, &mut Tracker),
    task: &str,
    path: &str,
    args: &Value,
    decoder: Option<&dyn LocalDecoder>,
    allowed: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    if path == "." || w.directory(path, false).is_ok() {
        return directory_listing(w, path, allowed);
    }
    let Some(data) = w
        .probe(path, true)
        .map_err(|_| "cannot read regular file")?
    else {
        tracker.record_not_found("read", path);
        return Err("file not found".into());
    };
    let size = data.len();
    let version = digest(&data);
    let extracted = extract::is_extractable_document(path);
    let mut converted = extracted;
    let text = if extracted {
        extract::extract_document_bytes(path, &data, decoder)?
    } else if let Some(s) = utf16(&data) {
        converted = true;
        s
    } else if binary::has_binary_extension(path) || is_likely_binary_bytes(&data[..size.min(4096)])
    {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        return Ok(
            json!({"content":describe_binary_file(&data,size),"total_lines":0,"file_size":size,"is_binary":true,"is_image":matches!(ext.as_str(),"png"|"jpg"|"jpeg"|"gif"|"webp"|"bmp"|"ico")}),
        );
    } else {
        models::strip_bom(std::str::from_utf8(&data).map_err(|_| "invalid UTF-8")?).to_owned()
    };
    let total = text.lines().count();
    let (offset, limit) = models::normalize_read_pagination(&args["offset"], &args["limit"], 10000);
    let (tail, limit) = models::tail_request(&args["offset"], limit);
    let start = models::tail_start(total, tail, offset);
    let mut content = String::new();
    let mut returned = 0;
    let mut clipped = false;
    let mut budget = 100_000usize;
    for (idx, line) in text.lines().skip(start - 1).take(limit).enumerate() {
        let prefix = format!("{}|", start + idx);
        if budget <= prefix.len() + 1 {
            clipped = true;
            break;
        }
        if !content.is_empty() {
            content.push('\n');
            budget -= 1;
        }
        content.push_str(&prefix);
        budget -= prefix.len();
        let snippet: String = line.chars().take(budget.min(10_000)).collect();
        if snippet.len() < line.len() {
            clipped = true;
        }
        budget -= snippet.chars().count();
        content.push_str(&snippet);
        returned += 1;
    }
    let end = (start - 1).saturating_add(returned);
    if !converted {
        let (complete, redacted) =
            tracker.note_read_coverage(path, &version, start, end, total, clipped);
        ledger.saw(
            task,
            path,
            &version,
            total == 0 || (!clipped && start == 1 && returned == total) || (complete && !redacted),
        );
    }
    let mut result = models::cell_read_fields(
        &content,
        args["programmatic"] == true,
        start,
        returned,
        total,
    );
    result["content"] = json!(content);
    result["total_lines"] = json!(total);
    result["file_size"] = json!(size);
    result["truncated"] = json!(clipped || end < total);
    result["truncated_lines"] = json!(clipped);
    result["is_binary"] = json!(false);
    result["is_image"] = json!(false);
    result["offset"] = json!(start);
    Ok(result)
}
pub(super) fn read_file_raw(w: &Workspace, path: &str) -> Result<Option<String>, String> {
    guards::validate_relative(path)?;
    if binary::has_binary_extension(path)
        || binary::has_opaque_document_extension(path)
        || binary::is_pdf_path(path)
    {
        return Err("binary document edit denied".into());
    }
    let Some(data) = w
        .probe(path, true)
        .map_err(|_| "cannot inspect workspace file")?
    else {
        return Ok(None);
    };
    if data.contains(&0) {
        return Err("binary file edit denied".into());
    }
    Ok(Some(String::from_utf8(data).map_err(|_| "invalid UTF-8")?))
}
pub(super) fn preserve(existing: Option<&str>, replacement: &str, whole: bool) -> String {
    let Some(prior) = existing else {
        return replacement.into();
    };
    let mut result = if whole {
        if let Some(ending) = models::detect_line_ending(prior) {
            models::normalize_line_endings(replacement, ending)
        } else {
            replacement.to_owned()
        }
    } else {
        replacement.to_owned()
    };
    if models::has_bom(prior) && !models::has_bom(&result) {
        result.insert(0, '\u{feff}');
    }
    result
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_NATIVE_FILE_READ", InputType::Text, None),
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("SCOOP", InputType::Text, None),
        Input::new("USERPROFILE", InputType::Text, None),
    ]
};

pub fn matches_image_extensions(value: &str) -> bool {
    matches!(
        value,
        ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".bmp" | ".ico"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        encoding => "utf-16",
    }
    Result {
        output => "",
        returncode => 0,
        stdin_error,
    }
}

pub const RAW_READ_MAX_BYTES: usize = 50 * 1024 * 1024;

crate::native::inputs::required! {
    Data {
        lines,
        total_lines,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Text {
        infinity ["Infinity"],
        na_n ["NaN"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_stdin_data ["stdin_data"],
        set_timeout ["timeout"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_stdin_error ["stdin_error"] truthy,
    }
}
