//! Local preview and explicit import against host-authorized history roots.
pub use super::foreign_sessions::MAX_LOG_BYTES;
use super::foreign_sessions::{walk, Candidate, Source};
use crate::persistence::housekeeping::maintenance::{
    ForeignOrigin, ForeignTurn, SessionMaintenance,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

type Roots = [(Source, PathBuf)];

pub fn display_title(parsed: &Value, source: Source) -> String {
    let user = parsed["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["role"] == "user")
        .and_then(|row| row["content"].as_str())
        .unwrap_or("");
    let mut lines = user.lines();
    let request = lines.any(|line| {
        let body = line.trim_start_matches('#');
        (1..=6).contains(&(line.len() - body.len()))
            && body.trim().eq_ignore_ascii_case("My request:")
    });
    let title = if request {
        lines.map(str::trim).find(|line| !line.is_empty())
    } else {
        None
    };
    title
        .or_else(|| parsed["title_guess"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or(source.label())
        .trim_start_matches(['#', ' '])
        .chars()
        .take(180)
        .collect()
}

fn candidates(roots: &Roots, source: Option<Source>) -> Vec<(String, Candidate)> {
    let mut rows = Vec::new();
    for (kind, root) in roots {
        if source.is_some_and(|s| s != *kind) {
            continue;
        }
        for item in walk(*kind, root) {
            let Some(path) = item.path.to_str() else {
                continue;
            };
            let hash = Sha256::digest(format!("{}:{path}", kind.id()).as_bytes());
            rows.push((format!("{hash:x}"), item));
        }
    }
    rows.sort_by(|a, b| b.1.mtime.total_cmp(&a.1.mtime).then_with(|| b.0.cmp(&a.0)));
    rows
}

pub fn resolve_foreign_session(
    roots: &Roots,
    handle: &str,
) -> Result<(Candidate, Value), &'static str> {
    if handle.len() != 64 || !handle.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("unknown session");
    }
    let (_, item) = candidates(roots, None)
        .into_iter()
        .find(|(id, _)| id == handle)
        .ok_or("session no longer available")?;
    let parsed = item.parse()?;
    Ok((item, parsed))
}

pub fn list_foreign_sessions(
    roots: &Roots,
    source: Option<Source>,
    offset: usize,
    limit: usize,
    host: &str,
) -> Result<Value, &'static str> {
    if !(1..=50).contains(&limit) {
        return Err("invalid session page");
    }
    let items = candidates(roots, source);
    let next = offset.saturating_add(limit);
    let mut rows = Vec::new();
    let mut unreadable = 0;
    for (id, item) in items.iter().skip(offset).take(limit) {
        let Ok(parsed) = item.parse() else {
            unreadable += 1;
            continue;
        };
        let turns = parsed["turns"].as_array().ok_or("invalid transcript")?;
        let excerpt: String = parsed["turns"][0]["content"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(200)
            .collect();
        rows.push(
            json!({"id":id,"source":item.source.id(),"label":item.source.label(),
            "title":display_title(&parsed,item.source),"cwd":parsed["cwd"],"mtime":item.mtime,
            "turn_count":turns.len(),"excerpt":excerpt}),
        );
    }
    Ok(
        json!({"sessions":rows,"next_offset":(next < items.len()).then_some(next),
        "host":host,"unreadable":unreadable}),
    )
}

fn foreign_origin(item: &Candidate, parsed: &Value) -> Result<ForeignOrigin, &'static str> {
    ForeignOrigin::new(
        item.source.db_name(),
        item.path.to_str().ok_or("invalid path")?,
        parsed["session_id"].as_str().map(str::to_owned),
    )
}

fn preview(turns: &[Value]) -> (Vec<Value>, bool) {
    let mut truncated = turns.len() > 40;
    let messages = turns[turns.len().saturating_sub(40)..]
        .iter()
        .map(|row| {
            let mut chars = row["content"].as_str().unwrap_or("").chars();
            let content: String = chars.by_ref().take(8000).collect();
            truncated |= chars.next().is_some();
            json!({"role":row["role"],"content":content})
        })
        .collect();
    (messages, truncated)
}

pub fn preview_foreign_session(
    roots: &Roots,
    handle: &str,
    db: &impl SessionMaintenance,
) -> Result<Value, &'static str> {
    let (item, parsed) = resolve_foreign_session(roots, handle)?;
    let existing = db
        .find_foreign_import(&foreign_origin(&item, &parsed)?)
        .map_err(|_| "session lookup failed")?
        .map(|id| id.to_string());
    let turns = parsed["turns"].as_array().ok_or("invalid transcript")?;
    let (messages, truncated) = preview(turns);
    Ok(
        json!({"messages":messages,"total":turns.len(),"truncated":truncated,
        "already_imported":existing,"cwd":parsed["cwd"]}),
    )
}

pub fn import_browser_session(
    roots: &Roots,
    handle: &str,
    db: &mut impl SessionMaintenance,
    profile: &str,
    authorized: bool,
    allow_cwd: impl Fn(&Path) -> bool,
) -> Result<Value, &'static str> {
    if !authorized || profile.trim().is_empty() {
        return Err("import not authorized");
    }
    let (item, parsed) = resolve_foreign_session(roots, handle)?;
    let cwd = parsed["cwd"].as_str().filter(|cwd| {
        let path = Path::new(cwd);
        path.is_absolute() && allow_cwd(path) && path.is_dir()
    });
    let turns = parsed["turns"]
        .as_array()
        .ok_or("invalid transcript")?
        .iter()
        .map(|r| {
            ForeignTurn::new(
                r["role"].as_str().ok_or("missing role")?,
                r["content"].as_str().ok_or("missing content")?,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let result = db
        .import_foreign_history(
            &foreign_origin(&item, &parsed)?,
            &turns,
            &display_title(&parsed, item.source),
            cwd,
            profile,
        )
        .map_err(|_| "session import failed")?;
    Ok(
        json!({"session_id":result.session_id.to_string(),"already_imported":result.already_imported}),
    )
}

crate::native::inputs::required! {
    Parsed {
        cwd,
        title_guess,
        turns,
    }
    Turn {
        content,
        role,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_title_and_page_limits() {
        let value =
            json!({"turns":[{"role":"user","content":"context\n## MY REQUEST:\n\n# Hello\nmore"}]});
        assert_eq!(display_title(&value, Source::Codex), "Hello");
        assert!(list_foreign_sessions(&[], None, 0, 51, "local").is_err());
        assert!(resolve_foreign_session(&[], "../log").is_err());
    }

    #[test]
    fn caps_messages_and_characters() {
        let mut turns = vec![json!({"role":"user","content":"ok"}); 41];
        turns[40]["content"] = Value::String("あ".repeat(8001));
        let (messages, truncated) = preview(&turns);
        assert!(truncated);
        assert_eq!(messages.len(), 40);
        assert_eq!(
            messages[39]["content"].as_str().unwrap().chars().count(),
            8000
        );
    }
}
