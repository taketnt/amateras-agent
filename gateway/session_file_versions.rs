//! Single-file history under the host's session-scoped checkpoint access.
use super::session_api_media::{encode, sniff};
use crate::agent::checkpoints::file_versions::{CheckpointedFile, FileVersion, RestoreManager};
use serde_json::{json, Value};
use std::io::{self, Read};
const MAX: u64 = 4 * 1024 * 1024;
const LARGE: &str = "This version is too large to preview.";
fn wire(s: &str) -> usize {
    json!(s).to_string().len() - 2
}
fn file_text(data: &[u8]) -> Option<&str> {
    if data.contains(&0) {
        None
    } else {
        std::str::from_utf8(data).ok()
    }
}
fn preview(file: &CheckpointedFile<'_>, version: &FileVersion) -> io::Result<Value> {
    if file.stored_size(version)? > MAX {
        return Ok(json!({"unavailable":LARGE}));
    }
    let data = file.content(&version.blob)?;
    if data.len() > MAX as usize {
        return Ok(json!({"unavailable":LARGE}));
    }
    if let Some((mime, _)) = sniff(&data) {
        return Ok(json!({"image":format!("data:{mime};base64,{}",encode(&data))}));
    }
    let Some(selected) = file_text(&data) else {
        return Ok(json!({"unavailable":"This file type has no preview."}));
    };
    let Some(room) = (MAX as usize).checked_sub(wire(selected)) else {
        return Ok(json!({"unavailable":LARGE}));
    };
    let mut current = Vec::new();
    if file.size()? > MAX
        || std::fs::File::open(file.path())?
            .take(MAX + 1)
            .read_to_end(&mut current)?
            > MAX as usize
    {
        return Ok(
            json!({"text":selected,"unavailable":"The current file is too large to compare."}),
        );
    }
    if file_text(&current).is_none() {
        return Ok(
            json!({"text":selected,"unavailable":"The current file is not text, so it cannot be compared."}),
        );
    }
    let diff = file.diff(&current, &data)?;
    if wire(&diff) > room {
        return Ok(json!({"text":selected,"unavailable":"The comparison is too large to show."}));
    }
    Ok(json!({"text":selected,"diff":diff}))
}
fn history(
    file: Option<&CheckpointedFile<'_>>,
    selected: Option<&str>,
) -> Result<Value, &'static str> {
    if selected.is_some_and(|v| v.trim().is_empty()) {
        return Err("invalid_params");
    }
    let Some(file) = file else {
        return Ok(json!({"enabled":false,"versions":[],"current_hash":""}));
    };
    let storage = |_: io::Error| "storage_unavailable";
    let versions = file.versions().map_err(storage)?;
    let current = file.digest().map_err(storage)?;
    let entries: Vec<_> = versions
        .iter()
        .map(|v| json!({"hash":v.hash,"timestamp":v.timestamp,"reason":v.reason}))
        .collect();
    let mut result = json!({"enabled":true,"current_hash":current,"versions":entries});
    if let Some(v) = file.matching(&versions, &current).map_err(storage)? {
        result["matches"] = json!(v.hash)
    }
    if let Some(hash) = selected {
        let version = file
            .select(&versions, hash)
            .map_err(|_| "invalid_checkpoint")?;
        result["preview"] = preview(file, version).map_err(storage)?;
    }
    Ok(result)
}
fn restore(
    file: &CheckpointedFile<'_>,
    manager: &mut dyn RestoreManager,
    hash: &str,
    current: &str,
) -> Value {
    if hash.trim().is_empty() || current.trim().is_empty() {
        return json!({"ok":false,"error":"invalid_params"});
    }
    match file.restore(manager, hash, current) {
        Ok(()) => json!({"ok":true}),
        Err(e) => json!({"ok":false,"error":e.to_string()}),
    }
}
// The host resolves only the authorized session's frozen checkpoint root.
use super::session_controls::{fields, text, AuthorityConnection, ControlResult};
use crate::persistence::core::errors::AuthorityRefusal;
pub fn file_history<'a>(
    connection: &AuthorityConnection,
    params: &Value,
    access: impl FnOnce(&str, &str) -> ControlResult<Option<CheckpointedFile<'a>>>,
) -> ControlResult {
    fields(params, &["session_id", "profile", "path", "hash"])?;
    let sid = connection.session(params, "session:read")?;
    let path = text(&params["path"])?;
    let selected = params
        .get("hash")
        .filter(|h| !h.is_null())
        .map(text)
        .transpose()?;
    let file = access(sid, path)?;
    history(file.as_ref(), selected).map_err(AuthorityRefusal::new)
}
pub fn file_restore<'a>(
    connection: &AuthorityConnection,
    params: &Value,
    access: impl FnOnce(&str, &str) -> ControlResult<CheckpointedFile<'a>>,
    manager: &mut dyn RestoreManager,
) -> ControlResult {
    fields(
        params,
        &["session_id", "profile", "path", "hash", "current_hash"],
    )?;
    let sid = connection.session(params, "session:control")?;
    let path = text(&params["path"])?;
    let hash = text(&params["hash"])?;
    let current = text(&params["current_hash"])?;
    let file = access(sid, path)?;
    Ok(restore(&file, manager, hash, current))
}

crate::native::inputs::fields! {
    Params {
        hash,
    }
}

pub const PREVIEW_BYTES: usize = 4 * 1024 * 1024;

crate::native::inputs::required! {
    Params {
        current_hash,
        hash,
        path,
    }
}

crate::native::inputs::assign! {
    Result {
        set_matches ["matches"],
        set_preview ["preview"],
    }
}
