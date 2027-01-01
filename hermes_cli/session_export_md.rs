//! Local Markdown/QMD export. The caller authorizes a destination directory.
//! Explicit redaction is applied before deriving any filename or metadata.
use super::session_export::{fenced, first, heading, iso, plain};
use crate::cron::jobs_time::now_epoch;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const EXPORTER_VERSION: &str = "amateras sessions export (md/qmd) v1";
const FOOTER: &str = "## Export verification";
const DIGEST: &str = "- SHA256 of exported body: `";
static NEXT: AtomicU64 = AtomicU64::new(0);

pub type ForceRedactor<'a> = dyn Fn(&str) -> Option<String> + 'a;

#[derive(Clone, Copy)]
pub enum Privacy<'a> {
    Redact(&'a ForceRedactor<'a>),
    ExplicitRaw,
}

pub fn redact_session_data(session: &Value, redact: &ForceRedactor<'_>) -> io::Result<Value> {
    fn mask(text: &str, redact: &ForceRedactor<'_>) -> io::Result<String> {
        redact(text).ok_or_else(|| io::Error::other("export redaction failed"))
    }
    match session {
        Value::String(s) => Ok(Value::String(mask(s, redact)?)),
        Value::Array(items) => items
            .iter()
            .map(|item| redact_session_data(item, redact))
            .collect::<io::Result<Vec<_>>>()
            .map(Value::Array),
        Value::Object(fields) => {
            let mut out = Map::new();
            for (key, value) in fields {
                let base = mask(key, redact)?;
                let mut unique = base.clone();
                let mut n = 2;
                while out.contains_key(&unique) {
                    unique = format!("{base}#{n}");
                    n += 1;
                }
                out.insert(unique, redact_session_data(value, redact)?);
            }
            Ok(Value::Object(out))
        }
        _ => Ok(session.clone()),
    }
}

fn session_id(session: &Value) -> String {
    first(session, &["id", "session_id"], "unknown-session")
}

fn segments(session: &Value) -> Vec<&Value> {
    match session["segments"].as_array() {
        Some(items) if !items.is_empty() => items.iter().filter(|s| s.is_object()).collect(),
        _ => vec![session],
    }
}

fn message_count(session: &Value) -> usize {
    segments(session)
        .iter()
        .filter_map(|s| s["messages"].as_array())
        .map(Vec::len)
        .sum()
}

fn timestamp(row: &Value, key: &str, fallback: &str) -> String {
    let value = &row[key];
    if value.is_null() || value == "" || value == 0 {
        iso(&row[fallback], false)
    } else {
        iso(value, false)
    }
}

fn block(value: &Value) -> io::Result<String> {
    Ok(fenced(&serde_json::to_string_pretty(value)?, "json"))
}

fn render_messages(session: &Value) -> io::Result<String> {
    if message_count(session) == 0 {
        return Ok("## Messages\n\n_No messages in this session._\n".into());
    }
    let groups = segments(session);
    let mut lines = vec!["## Messages\n".to_string()];
    for segment in &groups {
        if groups.len() > 1 {
            lines.push(format!(
                "## Compression segment: {}\n",
                heading(&session_id(segment))
            ));
        }
        for message in segment["messages"].as_array().into_iter().flatten() {
            let role = first(message, &["role"], "message");
            let name = first(message, &["name", "tool_name"], "");
            let mut label = role.to_lowercase();
            if role == "tool" && !name.is_empty() {
                label = format!("Tool — {name}");
            } else if let Some(c) = label.get_mut(..1) {
                c.make_ascii_uppercase();
            }
            let ts = timestamp(message, "created_at", "timestamp");
            if !ts.is_empty() {
                label.push_str(&format!(" — {ts}"));
            }
            lines.push(format!("### {}\n", heading(&label)));
            let text = match &message["content"] {
                Value::Null => String::new(),
                Value::String(s) => s.trim_end().to_owned(),
                v => block(v)?,
            };
            if !text.is_empty() {
                lines.push(format!("{text}\n"));
            }
            let calls = &message["tool_calls"];
            if !calls.is_null()
                && !calls.as_array().is_some_and(Vec::is_empty)
                && !calls.as_object().is_some_and(Map::is_empty)
                && calls != ""
            {
                lines.push(format!("\n\n## Tool calls\n\n{}\n", block(calls)?));
            }
            lines.push(String::new());
        }
    }
    Ok(format!("{}\n", lines.join("\n").trim_end()))
}

fn check_fmt(fmt: &str) -> io::Result<()> {
    match fmt {
        "md" | "qmd" => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected md or qmd",
        )),
    }
}

pub fn render_session_markdown(
    session: &Value,
    fmt: &str,
    include_verification: bool,
    exported_at: f64,
) -> io::Result<String> {
    check_fmt(fmt)?;
    if !session.is_object() || !exported_at.is_finite() {
        return Err(io::Error::other("invalid export"));
    }
    let id = session_id(session);
    if id.contains(char::is_control) || id.contains('`') {
        return Err(io::Error::other("invalid session id"));
    }
    let when = iso(&json!(exported_at), false);
    let count = message_count(session);
    let mut fields = vec![
        ("session_id", json!(id)),
        ("title", session["title"].clone()),
        ("source", session["source"].clone()),
        (
            "created_at",
            json!(timestamp(session, "started_at", "created_at")),
        ),
        (
            "updated_at",
            json!(timestamp(session, "last_active", "updated_at")),
        ),
        ("ended_at", json!(iso(&session["ended_at"], false))),
        ("model", session["model"].clone()),
        ("provider", session["provider"].clone()),
        ("cwd", session["cwd"].clone()),
        (
            "archived",
            json!(session["archived"] == true || session["archived"] == 1),
        ),
        ("message_count", json!(count)),
        (
            "tool_call_count",
            json!(session["tool_call_count"].as_u64().unwrap_or(0)),
        ),
    ];
    if session["lineage_session_ids"]
        .as_array()
        .is_some_and(|v| !v.is_empty())
    {
        fields.push((
            "lineage_session_ids",
            session["lineage_session_ids"].clone(),
        ));
    }
    fields.extend([
        ("format", json!(fmt)),
        ("exported_at", json!(when)),
        ("exporter", json!(EXPORTER_VERSION)),
    ]);
    let mut out = String::from("---\n");
    for (key, value) in fields {
        out.push_str(&format!("{key}: {value}\n"));
    }
    let title = heading(&first(session, &["title"], &id));
    out.push_str(&format!("---\n\n# {title}\n\nSession ID: `{id}`\n\n"));
    for (key, label) in [("source", "Source"), ("cwd", "Working directory")] {
        let value = heading(&plain(&session[key]));
        if !value.is_empty() {
            out.push_str(&format!("{label}: `{value}`\n\n"));
        }
    }
    out.push_str(&render_messages(session)?);
    if include_verification {
        let stored = session["message_count"].as_u64().unwrap_or(count as u64);
        out.push_str(&format!(
            "\n{FOOTER}\n\n- Session id: `{id}`\n- Exported messages: `{count}`\n\
             - Source DB message count at export: `{stored}`\n- Exported at: `{when}`\n{DIGEST}"
        ));
        let hash = Sha256::digest(format!("{out}pending`\n").as_bytes());
        out.push_str(&format!("{hash:x}`\n"));
    }
    Ok(out)
}

fn slug(value: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in value.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            if gap {
                out.push('-');
                gap = false;
            }
            out.push(c);
        } else {
            gap = true;
        }
    }
    out.trim_matches(['.', '-', '_'])
        .chars()
        .take(limit)
        .collect()
}

pub fn safe_session_filename(session: &Value, fmt: &str) -> io::Result<String> {
    check_fmt(fmt)?;
    let id = slug(&session_id(session), 100);
    let title = slug(&plain(&session["title"]), 60).to_ascii_lowercase();
    let id = if id.is_empty() {
        "unknown-session"
    } else {
        &id
    };
    let title = if title.is_empty() { "session" } else { &title };
    Ok(format!("{id}-{title}.{fmt}"))
}

pub fn file_sha256(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub fn verify_export_file(path: &Path, session: &Value) -> (bool, &'static str) {
    let Ok(text) = fs::read_to_string(path) else {
        return (false, "file missing or unreadable");
    };
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let Some((body, marker)) = text.rsplit_once(DIGEST) else {
        return (false, "sha256 marker missing");
    };
    let Some(hash) = marker.strip_suffix("`\n") else {
        return (false, "sha256 mismatch");
    };
    let expected = Sha256::digest(format!("{body}{DIGEST}pending`\n").as_bytes());
    if hash != format!("{expected:x}") {
        return (false, "sha256 mismatch");
    }
    let Some((_, footer)) = body.rsplit_once(format!("\n{FOOTER}\n").as_str()) else {
        return (false, "verification footer missing");
    };
    let count = message_count(session);
    let id = session_id(session);
    if !footer
        .lines()
        .any(|s| s == format!("- Exported messages: `{count}`"))
    {
        return (false, "message count mismatch");
    }
    if !footer.lines().any(|s| s == format!("- Session id: `{id}`")) {
        return (false, "session id mismatch");
    }
    (true, "ok")
}

fn directory(dir: &Path) -> io::Result<PathBuf> {
    if dir.as_os_str().is_empty() {
        return Err(io::Error::other("missing export directory"));
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    if !dir.symlink_metadata()?.file_type().is_dir() {
        return Err(io::Error::other("expected a real directory"));
    }
    dir.canonicalize()
}

// Never truncate an existing file. Publishing a new name via hard link also
// protects the no-overwrite case against a target created during the write.
fn publish(path: &Path, data: &[u8], force: bool) -> io::Result<()> {
    if let Ok(metadata) = path.symlink_metadata() {
        if !force || !metadata.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "target exists",
            ));
        }
    }
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".export-{}-{serial}.tmp", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        if force {
            fs::rename(&tmp, path)
        } else {
            fs::hard_link(&tmp, path)?;
            fs::remove_file(&tmp)
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub struct WrittenExport {
    path: PathBuf,
    entry: Value,
}

impl WrittenExport {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn write_session_markdown(
    session: &Value,
    output_dir: &Path,
    fmt: &str,
    force: bool,
    privacy: Privacy<'_>,
) -> io::Result<WrittenExport> {
    let masked;
    let row = match privacy {
        Privacy::ExplicitRaw => session,
        Privacy::Redact(redactor) => {
            masked = redact_session_data(session, redactor)?;
            &masked
        }
    };
    let name = safe_session_filename(row, fmt)?;
    let exported_at = now_epoch();
    let body = render_session_markdown(row, fmt, true, exported_at)?;
    let path = directory(output_dir)?.join(name);
    publish(&path, body.as_bytes(), force)?;
    let id = session_id(row);
    let lineage = row["lineage_session_ids"]
        .as_array()
        .filter(|ids| !ids.is_empty())
        .cloned()
        .unwrap_or_else(|| vec![json!(id)]);
    let entry = json!({
        "session_id":id, "lineage_session_ids":lineage,
        "path":path.file_name().and_then(|s| s.to_str()),
        "format":fmt, "message_count":message_count(row),
        "sha256":format!("{:x}", Sha256::digest(body.as_bytes())), "exported_at":exported_at
    });
    Ok(WrittenExport { path, entry })
}

/// Append only metadata derived from the same masked session as the file.
/// Serialize writers across processes via a create-new lock, replacing the
/// manifest atomically so its destination can never be a followed symlink.
pub fn append_manifest_entry(export: &WrittenExport) -> io::Result<PathBuf> {
    let parent = export
        .path
        .parent()
        .ok_or_else(|| io::Error::other("missing directory"))?;
    let manifest = parent.join("manifest.jsonl");
    let lock = parent.join(".manifest.lock");
    let guard = File::create_new(&lock)?;
    let result = (|| {
        if !export.path.symlink_metadata()?.file_type().is_file()
            || export.entry["sha256"] != file_sha256(&export.path)?
        {
            return Err(io::Error::other("export changed"));
        }
        let mut data = match manifest.symlink_metadata() {
            Ok(meta) if meta.file_type().is_file() => fs::read(&manifest)?,
            Ok(_) => return Err(io::Error::other("invalid manifest destination")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(err) => return Err(err),
        };
        if !data.is_empty() && !data.ends_with(b"\n") {
            data.push(b'\n');
        }
        serde_json::to_writer(&mut data, &export.entry)?;
        data.push(b'\n');
        publish(&manifest, &data, true)?;
        Ok(manifest)
    })();
    drop(guard);
    fs::remove_file(lock)?;
    result
}

crate::native::patterns::compiled!(
    SHA_LINE_PATTERN,
    r#"- SHA256 of exported body: `([0-9a-f]{64})`"#
);

crate::native::inputs::fields! {
    Message {
        content,
        created_at,
        name,
        role || "message",
        timestamp,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        archived,
        created_at,
        cwd,
        ended_at,
        id,
        last_active,
        lineage_session_ids,
        model,
        provider,
        segments,
        session_id || "unknown-session",
        source,
        started_at,
        tool_call_count || 0,
        updated_at,
    }
}

crate::native::inputs::required! {
    Session {
        lineage_session_ids,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Message {
        created_at_or_timestamp ["created_at", "timestamp"],
        name_or_tool_name ["name", "tool_name"],
    }
    Session {
        id_or_session_id ["id", "session_id"],
        last_active_or_updated_at ["last_active", "updated_at"],
        started_at_or_created_at ["started_at", "created_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Seg {
        messages || [],
    }
    Segment {
        messages || [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_includes_titles_nested_fields_and_colliding_keys() {
        let row = json!({
            "title":"secret", "segments":[{"messages":[{"tool_calls":[{"args":"secret"}]}]}],
            "secretA":1, "secretB":2
        });
        let clean = redact_session_data(&row, &|s| {
            Some(if s.contains("secret") {
                "***".into()
            } else {
                s.into()
            })
        })
        .unwrap();
        assert_eq!(clean["***"], 1);
        assert_eq!(clean["***#2"], 2);
        assert!(!clean.to_string().contains("secret"));
        assert_eq!(row["title"], "secret");
        assert!(redact_session_data(&row, &|_| None).is_err());
    }

    #[test]
    fn local_export_verification_and_overwrite_protection() {
        let dir = std::env::temp_dir().join(format!(
            "amateras-export-{}-{}",
            std::process::id(),
            now_epoch().to_bits()
        ));
        fs::create_dir(&dir).unwrap();
        let row = json!({
            "id":"../s", "title":"secret", "messages":[
                {"role":"user","content":"secret\n## Export verification\ntext"}
            ]
        });
        let mask = |s: &str| Some(s.replace("secret", "masked"));
        let save = |force| write_session_markdown(&row, &dir, "qmd", force, Privacy::Redact(&mask));
        let saved = save(false).unwrap();
        assert_eq!(saved.path.parent().unwrap(), dir.canonicalize().unwrap());
        assert_eq!(saved.path.file_name().unwrap(), "s-masked.qmd");
        assert!(!fs::read_to_string(&saved.path).unwrap().contains("secret"));
        assert_eq!(verify_export_file(&saved.path, &row), (true, "ok"));
        assert!(save(false).is_err());
        let manifest = append_manifest_entry(&saved).unwrap();
        let record: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["sha256"], file_sha256(&saved.path).unwrap());
        fs::write(&saved.path, "changed").unwrap();
        assert!(!verify_export_file(&saved.path, &row).0);
        assert!(append_manifest_entry(&saved).is_err());
        let replaced = save(true).unwrap();
        append_manifest_entry(&replaced).unwrap();
        assert_eq!(fs::read_to_string(manifest).unwrap().lines().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
