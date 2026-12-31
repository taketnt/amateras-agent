//! Write to the physical message target of an authorized subscribed session.
use super::session_controls::{fields, invalid, AuthorityConnection, ControlResult};
use crate::persistence::{
    conversation::messages::{LatestRowIdOptions, MessageRepository},
    core::{
        errors::AuthorityRefusal,
        identity::{MessageId, SessionId},
    },
};
use serde_json::{json, Value};
pub fn react<R: MessageRepository>(
    conn: &AuthorityConnection,
    p: &Value,
    repo: &R,
    physical_target: impl FnOnce(&str) -> Option<SessionId>,
) -> ControlResult {
    fields(
        p,
        &[
            "session_id",
            "profile",
            "row_id",
            "newest_role",
            "emoji",
            "author",
        ],
    )?;
    let sid = conn.session(p, "session:submit")?;
    let not_found = || AuthorityRefusal::new("not_found");
    let storage = |_: R::Error| AuthorityRefusal::new("storage_unavailable");
    let target = physical_target(sid).ok_or_else(not_found)?;
    let author = match &p["author"] {
        Value::Null => "user",
        Value::String(s) if s.is_empty() => "user",
        Value::String(s) if matches!(s.as_str(), "user" | "agent") => s.as_str(),
        _ => return Err(invalid()),
    };
    let emoji = if p["emoji"].is_null() {
        None
    } else {
        Some(
            p["emoji"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?
                .to_owned(),
        )
    };
    let id = if p["row_id"].is_null() {
        let role = p["newest_role"]
            .as_str()
            .filter(|s| matches!(*s, "user" | "assistant"))
            .ok_or_else(invalid)?;
        repo.latest_row_id(
            target.clone(),
            LatestRowIdOptions {
                role: role.into(),
                ..Default::default()
            },
        )
        .map_err(storage)?
        .ok_or_else(not_found)?
    } else {
        MessageId(p["row_id"].as_i64().ok_or_else(invalid)?)
    };
    let row = id.0;
    let reactions = repo
        .set_reaction(target, id, emoji, author.into())
        .map_err(storage)?
        .ok_or_else(not_found)?;
    let items: Vec<_> = reactions
        .into_iter()
        .map(|r| {
            let mut item = json!({"emoji":r.emoji,"author":r.author,"at":r.at});
            if r.seen {
                item["seen"] = json!(true);
            }
            item
        })
        .collect();
    Ok(json!({"row_id":row,"reactions":items}))
}

crate::native::inputs::fields! {
    Params {
        emoji,
        newest_role,
        row_id,
    }
}
