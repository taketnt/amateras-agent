//! Session slash commands. The host performs mutations against the observed revision.
use super::{
    session_mutation_compress::{compress_preview_fields, compress_request},
    session_transcript::load_transcript,
    slash_commands_branch_thread::{branch_thread_parent, parse_branch_args},
    slash_commands_status::HISTORY_UNREADABLE,
};
use rusqlite::Connection;
use serde_json::{json, Value};

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn principal(v: &Value) -> &str {
    v["user_id_alt"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| s(v, "user_id"))
}
fn dm(v: &Value) -> bool {
    matches!(
        s(v, "chat_type").to_ascii_lowercase().as_str(),
        "dm" | "direct" | "private"
    )
}
pub fn same_origin_chat(current: &Value, origin: &Value) -> bool {
    if s(current, "platform").is_empty()
        || ["platform", "chat_id", "thread_id", "profile", "scope_id"]
            .iter()
            .any(|k| s(current, k) != s(origin, k))
    {
        return false;
    }
    let same = !principal(current).is_empty() && principal(current) == principal(origin);
    if dm(current) {
        return dm(origin) && (!s(current, "chat_id").is_empty() || same);
    }
    if dm(origin) {
        return false;
    }
    same || (!s(current, "chat_id").is_empty()
        && !s(current, "chat_type").is_empty()
        && (origin["shared_session"] == true
            || (principal(origin).is_empty() && current["shared_session"] == true)))
}
pub fn persisted_row_proves_owner(source: &Value, row: &Value, shared: bool) -> bool {
    let uid = s(source, "user_id");
    let chat = s(source, "chat_id");
    if uid.is_empty()
        || s(row, "source").is_empty()
        || s(row, "source") != s(source, "platform")
        || s(source, "thread_id") != s(row, "thread_id")
        || chat != s(row, "chat_id")
    {
        return false;
    }
    let alt = !s(source, "user_id_alt").is_empty();
    if dm(source) || s(source, "chat_type").is_empty() {
        return (!alt || !chat.is_empty()) && s(row, "user_id") == uid;
    }
    !chat.is_empty() && (shared || (!alt && s(row, "user_id") == uid))
}
/// Call only after binding the store to the caller's profile.
pub fn resume_target_allowed(
    source: &Value,
    origin: Option<&Value>,
    row: &Value,
    shared: bool,
    cross_room: bool,
    admin: bool,
) -> bool {
    if cross_room && admin {
        return true;
    }
    origin.map_or_else(
        || persisted_row_proves_owner(source, row, shared),
        |o| same_origin_chat(source, o),
    )
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct ResumeArgs {
    pub all: bool,
    pub unnamed: bool,
    pub cross_room: bool,
    pub target: String,
    pub query: Option<String>,
}
fn words(raw: &str) -> Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = raw.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote != Some('\'') => current.push(chars.next().ok_or("invalid_escape")?),
            '"' | '\'' if quote.is_none() => quote = Some(c),
            _ if quote == Some(c) => quote = None,
            _ if quote.is_none() && c.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(c),
        }
    }
    if quote.is_some() {
        return Err("unclosed_quote");
    }
    if !current.is_empty() {
        out.push(current);
    }
    Ok(out)
}
pub fn parse_resume_args(raw: &str) -> Result<ResumeArgs, &'static str> {
    let mut out = ResumeArgs::default();
    let mut parts = words(raw)?;
    parts.retain(|v| match v.as_str() {
        "--all" => {
            out.all = true;
            false
        }
        "--cross-room" => {
            out.cross_room = true;
            false
        }
        _ => true,
    });
    for (i, arg) in parts.iter().enumerate() {
        match arg.to_ascii_lowercase().as_str() {
            "list" | "ls" => continue,
            "all" => out.all = true,
            "full" | "--full" => out.unnamed = true,
            "search" | "find" => {
                out.query = Some(parts[i + 1..].join(" "));
                break;
            }
            _ => {
                out.target = parts[i..].join(" ");
                for (open, close) in [('<', '>'), ('[', ']'), ('"', '"'), ('\'', '\'')] {
                    if let Some(name) = out
                        .target
                        .strip_prefix(open)
                        .and_then(|v| v.strip_suffix(close))
                    {
                        out.target = name.trim().into();
                        break;
                    }
                }
                break;
            }
        }
    }
    Ok(out)
}
pub fn branch_message(msg: &Value) -> Value {
    let mut row = json!({"role":msg["role"].as_str().unwrap_or("user"),"tool_name":msg["tool_name"].as_str().or_else(||msg["name"].as_str())});
    for k in [
        "content",
        "tool_calls",
        "tool_call_id",
        "finish_reason",
        "reasoning",
        "reasoning_content",
        "reasoning_details",
        "codex_reasoning_items",
        "codex_message_items",
        "timestamp",
        "data_use",
        "api_content",
    ] {
        row[k] = msg[k].clone();
    }
    for k in ["tool_calls", "data_use"] {
        if row[k].is_null() {
            row[k] = json!([]);
        }
    }
    row
}
pub fn branch_plan(source: &Value, raw: &str, history: &[Value]) -> Value {
    let (here, title) = parse_branch_args(raw);
    let parent = if here {
        None
    } else {
        branch_thread_parent(source)
    };
    json!({"title":title,"parent":parent,"messages":history.iter().map(branch_message).collect::<Vec<_>>()})
}
pub fn compress_preview(
    db: &Connection,
    sid: &str,
    args: &str,
    estimate: impl FnOnce(&[Value]) -> usize,
) -> Result<Value, &'static str> {
    let request = compress_request(&json!({"focus":args}))?;
    if !request.preview {
        return Err("explicit_preview_required");
    }
    let rows: Vec<_> = load_transcript(db, sid)
        .map_err(|_| HISTORY_UNREADABLE)?
        .into_iter()
        .filter(|v| {
            matches!(v["role"].as_str(), Some("assistant" | "user"))
                && !v["content"].is_null()
                && v["content"] != ""
        })
        .collect();
    Ok(compress_preview_fields(&rows, &request, estimate(&rows)))
}
pub fn discard_command_for(source: &Value) -> &'static str {
    if source["platform"] == "slack" {
        "/amateras discard"
    } else {
        "/discard"
    }
}
pub fn discard_lost_turns(
    db: &Connection,
    sid: &str,
    mut resolve_as_owner: impl FnMut(&str, &str, i64) -> bool,
) -> rusqlite::Result<usize> {
    let mut stmt=db.prepare("SELECT admission_id,generation FROM session_admissions WHERE target_session_id=? AND status='unknown' ORDER BY seq")?;
    let rows = stmt
        .query_map([sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    Ok(rows
        .into_iter()
        .filter(|(id, g)| resolve_as_owner(sid, id, *g))
        .count())
}

crate::native::inputs::fields! {
    Msg {
        name,
        role => "user",
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        turns_undone || 1,
        undo_since,
    }
    Row {
        chat_type,
        id || "",
        is_current_session,
        origin_json,
        source,
        thread_id || "",
        title,
    }
}

pub const RESET_CLEANUP_TIMEOUT_S: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Capabilities {
        allows_users_to_create_topics,
        checked,
        has_topics_enabled,
    }
    LiveView {
        content,
    }
    Target {
        id,
        title,
    }
}

crate::native::inputs::required! {
    Report {
        lines,
    }
    Result {
        rewound_count,
        target_text,
        turns_undone,
    }
    RewindResult {
        target_text,
    }
    Row {
        data_use,
        tool_calls,
    }
    Summary {
        headline,
        note,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        tool_name_or_name ["tool_name", "name"],
    }
    Target {
        title_or_id ["title", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model => {},
    }
    Origin {
        shared_session,
    }
    RuntimeKwargs {
        api_mode || "",
    }
}

crate::native::inputs::assign! {
    Row {
        set_data_use ["data_use"],
        set_title ["title"],
        set_tool_calls ["tool_calls"],
    }
    RuntimeKwargs {
        set_gateway_session_key ["gateway_session_key"],
        set_platform ["platform"],
        set_reasoning_config ["reasoning_config"],
    }
}

crate::native::inputs::checks! {
    Capabilities {
        allows_users_to_create_topics_is_false ["allows_users_to_create_topics"] eq => false,
        has_checked ["checked"] truthy,
        has_topics_enabled_is_false ["has_topics_enabled"] eq => false,
    }
    Row {
        has_user_id ["user_id"] truthy,
    }
}

crate::native::inputs::normalized! {
    RuntimeKwargs {
        api_mode_lower ["api_mode"] lower true true => "",
    }
}
