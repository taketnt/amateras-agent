//! ACP edits require a separate response for every proposal.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_local_mcp::validate_servers,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);
pub fn validate_editor(source: &str, editor: &Value) -> SessionResult<()> {
    if editor.is_null() {
        return Ok(());
    }
    let invalid = |field: &str| AuthorityRefusal::with_context("invalid_params", Some(field), None);
    if source != "acp" {
        return Err(invalid("editor"));
    }
    let fields = editor.as_object().ok_or_else(|| invalid("editor"))?;
    for key in fields.keys() {
        if !matches!(key.as_str(), "mcp_servers" | "edit_approval_policy") {
            return Err(invalid(&format!("editor.{key}")));
        }
    }
    if fields
        .get("edit_approval_policy")
        .is_some_and(|v| v != "ask")
    {
        return Err(invalid("editor.edit_approval_policy"));
    }
    if let Some(servers) = fields.get("mcp_servers") {
        validate_servers(servers)?
    }
    Ok(())
}
pub fn request_editor_edit(
    route: &str,
    proposal: &Value,
    notify: impl FnOnce(&str, &str, Value) -> Option<Value>,
) -> bool {
    let Some(path) = proposal["path"].as_str().filter(|p| !p.is_empty()) else {
        return false;
    };
    if route.is_empty() {
        return false;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let key = format!(
        "editor-{:x}-{:x}-{:x}",
        std::process::id(),
        now,
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let data = json!({"command":format!("Edit {path}"),"description":"Approve proposed file change",
"pattern_key":key,"pattern_keys":[key],"allow_session":false,"allow_permanent":false,"edit":proposal});
    notify(route, "acp", data).is_some_and(|d| d["resolved"] == true && d["choice"] == "once")
}

crate::native::inputs::required! {
    Data {
        pattern_key,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Decision {
        choice,
        resolved,
    }
    Editor {
        edit_approval_policy => "ask",
    }
}

crate::native::inputs::assign! {
    Data {
        set_pattern_keys ["pattern_keys"],
    }
}

crate::native::inputs::checks! {
    Decision {
        choice_is_once ["choice"] eq => "once",
    }
}
