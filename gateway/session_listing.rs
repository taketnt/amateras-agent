//! Stored picker pages. A cursor is a filter-bound position, never a permission.
use super::{
    session_local::Actor,
    session_local_migration::{legacy_row, rule, NativeTransports},
};
use crate::{
    persistence::{
        authority::vocabulary::OwnerRule,
        sqlite::{
            authority::{_binding_history, _local},
            conversation::_store::{
                model_config::compression_tip_on, sessions::get_session,
                sql_common::sql_session_last_active,
            },
        },
    },
    session_rules::legacy_local as legacy,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const BATCH: i64 = 200;
const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
pub fn check_page_params(p: &Value) -> Result<(), &'static str> {
    let query = &p["query"];
    let cursor = &p["cursor"];
    if query.is_null() && cursor.is_null() {
        return Ok(());
    }
    if p["scope"] != "stored" || p.get("title").is_some() {
        return Err(if query.is_null() { "cursor" } else { "query" });
    }
    if !query.is_null()
        && !query
            .as_str()
            .is_some_and(|v| !v.trim().is_empty() && v.chars().count() <= 200)
    {
        return Err("query");
    }
    if !cursor.is_null() && !cursor.is_string() {
        return Err("cursor");
    }
    Ok(())
}

fn digest(workspace: Option<&str>, query: Option<&str>, hidden: bool) -> String {
    let s = format!("[{}, {}, {}]", json!(workspace), json!(query), hidden);
    let mut ascii = String::new();
    for c in s.encode_utf16() {
        if c < 127 {
            ascii.push(c as u8 as char);
        } else {
            ascii.push_str(&format!("\\u{c:04x}"));
        }
    }
    format!("{:x}", Sha256::digest(ascii.as_bytes()))[..32].to_string()
}

fn encode_cursor(offset: i64, binding: &str) -> String {
    let raw = format!("[\"l1\", {offset}, \"{binding}\"]");
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0usize);
    for b in raw.bytes() {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(B64[((acc >> bits) & 63) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B64[((acc << (6 - bits)) & 63) as usize] as char);
    }
    out
}
fn decode_cursor(cursor: &str, binding: &str) -> Result<i64, &'static str> {
    if cursor.len() > 1024 {
        return Err("cursor");
    }
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0usize);
    for b in cursor.bytes() {
        acc = (acc << 6) | B64.iter().position(|x| *x == b).ok_or("cursor")? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    let held: Value = serde_json::from_slice(&out).map_err(|_| "cursor")?;
    if held[0] != "l1" || held[2] != binding || held.as_array().map(Vec::len) != Some(3) {
        return Err("cursor");
    }
    held[1]
        .as_i64()
        .filter(|v| *v >= 0 && encode_cursor(*v, binding) == cursor)
        .ok_or("cursor")
}

pub fn legacy_readable(
    db: &Connection,
    actor: &Actor,
    profile: &str,
    transports: &NativeTransports,
    owner: &OwnerRule,
    sid: &str,
) -> rusqlite::Result<bool> {
    if actor.profile != profile || !transports.native_reader(actor) {
        return Ok(false);
    }
    let Some(row) = get_session(db, sid)? else {
        return Ok(false);
    };
    if legacy::validate_legacy_row(
        profile,
        &legacy_row(&row),
        Some(&actor.subject),
        Some(&rule(owner)),
    )
    .is_err()
    {
        return Ok(false);
    }
    match _binding_history::authorize_history(
        db,
        sid,
        profile,
        &actor.subject,
        true,
        Some(true),
        Some(owner),
    ) {
        Ok(ok) => Ok(ok),
        Err(e) if matches!(e.refusal_reason(), Some("permission_denied" | "not_found")) => {
            Ok(false)
        }
        Err(_) => Err(rusqlite::Error::InvalidQuery),
    }
}

fn closed_owner(
    db: &Connection,
    actor: &Actor,
    owner: &OwnerRule,
    sid: &str,
    chat: &str,
) -> rusqlite::Result<bool> {
    let Ok(binding) = _local::receipt(db, chat) else {
        return Ok(false);
    };
    if binding.profile_id != actor.profile
        || binding.current_target().0 != sid
        || (!legacy::same_owner(&binding.principal_id, &actor.subject, Some(&rule(owner)))
            && !actor.allows("session:operator"))
    {
        return Ok(false);
    }
    db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND ended_at IS NOT NULL)
        AND NOT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?2 AND status!='terminal')",
        [sid,chat],|r|r.get(0))
}

#[allow(clippy::too_many_arguments)]
pub fn stored_picker_sessions(
    db: &Connection,
    actor: &Actor,
    profile: &str,
    transports: &NativeTransports,
    owner: &OwnerRule,
    params: &Value,
    limit: usize,
    mountable: impl Fn(&str) -> bool,
    live_closed: impl Fn(&str) -> Option<bool>,
) -> Result<Value, &'static str> {
    check_page_params(params)?;
    if actor.profile != profile {
        return Err("profile_mismatch");
    }
    if limit == 0 {
        return Err("invalid_params");
    }
    let workspace = params["workspace"].as_str();
    let query = params["query"].as_str();
    let hidden = params["include_hidden"] == true;
    let binding = digest(workspace, query, hidden);
    let mut offset = params["cursor"]
        .as_str()
        .map(|c| decode_cursor(c, &binding))
        .transpose()?
        .unwrap_or(0);
    if !transports.native_reader(actor) {
        return Ok(json!({"sessions":[],"scope":"stored","next_cursor":null}));
    }
    let fail = |_: rusqlite::Error| "storage_unavailable";
    let tx = db.unchecked_transaction().map_err(fail)?;
    let mut sessions = vec![];
    let mut seen = HashSet::new();
    let mut exhausted = false;
    let sql=format!("SELECT s.id FROM sessions s WHERE s.source NOT IN ('kanban','tool','oneshot','api_server','subagent')
        AND s.parent_session_id IS NULL AND COALESCE(s.archived,0)=0 AND (?1 OR s.hidden=0)
        AND (?2 IS NULL OR s.workspace_key=?2)
        AND (?3 IS NULL OR instr(lower(coalesce(s.title,'')),lower(?3))>0 OR instr(lower(s.id),lower(?3))>0)
        ORDER BY {} DESC,s.id LIMIT ?4 OFFSET ?5",sql_session_last_active("s"));
    while sessions.len() < limit {
        let mut stmt = tx.prepare(&sql).map_err(fail)?;
        let ids = stmt
            .query_map(params![hidden, workspace, query, BATCH, offset], |r| {
                r.get::<_, String>(0)
            })
            .map_err(fail)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(fail)?;
        let end = offset.checked_add(ids.len() as i64).ok_or("cursor")?;
        for root in &ids {
            offset += 1;
            let Some(row) = get_session(&tx, root).map_err(fail)? else {
                continue;
            };
            let sid = compression_tip_on(&tx, root).map_err(fail)?;
            let Some(tip) = get_session(&tx, &sid).map_err(fail)? else {
                continue;
            };
            if [&row, &tip].iter().any(|r| {
                r["profile_name"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty() && p != profile)
            }) {
                continue;
            }
            if !hidden && (tip["hidden"] == true || tip["hidden"] == 1) {
                continue;
            }
            let source = row["source"].as_str().unwrap_or("");
            let local = matches!(source, "cli" | "tui" | "gui" | "desktop" | "local" | "cron")
                || legacy::client_history_row(&legacy_row(&row), Some(&rule(owner)));
            let chat = tip["chat_id"].as_str().unwrap_or("");
            let (id, resolved, title) = if !local {
                if !matches!(
                    source,
                    "slack" | "a2a" | "teams" | "google_chat" | "googlechat" | "line"
                ) || !mountable(root)
                {
                    continue;
                }
                (root.as_str(), root.as_str(), row["title"].as_str())
            } else if !chat.is_empty() {
                let closed = match live_closed(chat) {
                    Some(authorized_and_closed) => authorized_and_closed,
                    None => closed_owner(&tx, actor, owner, &sid, chat).map_err(fail)?,
                };
                if !closed {
                    continue;
                }
                (
                    chat,
                    chat,
                    tip["title"]
                        .as_str()
                        .filter(|t| !t.is_empty())
                        .or_else(|| row["title"].as_str()),
                )
            } else {
                if !legacy_readable(&tx, actor, profile, transports, owner, &sid).map_err(fail)? {
                    continue;
                }
                (root.as_str(), sid.as_str(), row["title"].as_str())
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            let mut item = json!({"id":id,"session_id":resolved,"resolved_id":resolved,
                "title":title.unwrap_or(""),"source":tip["source"],"started_at":row["started_at"],
                "message_count":row.get("message_count").unwrap_or(&row["row_count"]),"model":tip["model"],"running":false});
            if params["picker"] == true {
                for key in ["cwd", "git_repo_root", "pinned", "last_active"] {
                    item[key] = row[key].clone();
                }
            }
            sessions.push(item);
            if sessions.len() == limit {
                break;
            }
        }
        if ids.len() < BATCH as usize {
            exhausted = offset == end;
            break;
        }
    }
    tx.commit().map_err(fail)?;
    Ok(
        json!({"sessions":sessions,"scope":"stored","next_cursor":(!exhausted).then(||encode_cursor(offset,&binding))}),
    )
}

crate::native::inputs::fields! {
    Params {
        cursor,
        query,
        scope,
    }
}

pub const CURSOR_MAX_CHARS: usize = 1024;
pub const QUERY_MAX_CHARS: usize = 200;

crate::native::inputs::required! {
    Closed {
        id,
    }
    Receipt {
        principal_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        title ["title"],
    }
}

crate::native::inputs::checks! {
    Params {
        scope_is_not_stored ["scope"] ne => "stored",
    }
}
