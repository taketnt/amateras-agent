//! Local CLI session operations. A retry returns text to the caller, never executes it.
use super::{
    cli_abandoned_turn::Conversation,
    cli_session_switch::{end_current_session, sync_agent_to_session, Agent, SessionStore},
    session_export::{load_save_snapshot, render_session_for_save},
    session_export_html::generate_html_export,
    session_export_md::{redact_session_data, Privacy},
    sessions_cmd::{list_sessions, Listing},
};
use crate::{
    persistence::{
        core::identity::SessionId,
        housekeeping::maintenance::SessionMaintenance,
        sqlite::conversation::_store::{
            rewind::{plan_user_turn_rewind, rewind_user_turn},
            uid_projection::{active, id, stored_rows},
        },
    },
    session_rules::session_ids::{new_session_id, DEFAULT_HEX_LEN},
};
use rusqlite::Connection;
use serde_json::Value;

pub use crate::agent::checkpoints::refs::resolve_checkpoint_ref;

pub fn list_recent_sessions(db: &Connection, limit: usize) -> rusqlite::Result<Vec<Value>> {
    list_sessions(
        db,
        &Listing {
            source: Some("cli"),
            all: false,
            pinned: false,
            limit,
        },
    )
    .map(|(rows, _)| rows)
}

pub fn new_session(
    cli: &mut Conversation,
    store: &mut dyn SessionStore,
    mut agent: Option<&mut dyn Agent>,
    title: Option<&str>,
) -> Result<String, String> {
    let sid = new_session_id(None, DEFAULT_HEX_LEN).map_err(|e| e.to_string())?;
    if !cli.session_id.is_empty() {
        if let Some(a) = &mut agent {
            a.flush_messages(&cli.history)?;
        }
        let warning =
            end_current_session(store, None, &cli.session_id, &cli.history, "new_session");
        if warning.end_failed {
            return Err("previous session could not be finalized".into());
        }
    }
    sync_agent_to_session(agent, &sid, None, "new_session", &[]);
    *cli = Conversation {
        session_id: sid.clone(),
        pending_title: title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        ..Conversation::default()
    };
    Ok(sid)
}

pub fn save_conversation(
    store: &impl SessionMaintenance,
    sid: &str,
    fmt: &str,
    config: &Value,
    privacy: Privacy<'_>,
) -> Result<String, String> {
    let raw = load_save_snapshot(store, &SessionId::from(sid), fmt, config)?
        .ok_or("session not found")?;
    let snapshot = match privacy {
        Privacy::Redact(redact) => redact_session_data(&raw, redact).map_err(|e| e.to_string())?,
        Privacy::ExplicitRaw => raw,
    };
    render_session_for_save(&snapshot, fmt, |data| Ok(generate_html_export(data)))
        .map_err(String::from)
}

pub fn undo_content_to_text(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["type"] == "text")
        .filter_map(|row| row["text"].as_str().filter(|s| !s.is_empty()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, PartialEq)]
pub struct Rewound {
    pub text: String,
    pub turns: usize,
    pub messages: usize,
}

fn rewind(
    cli: &mut Conversation,
    db: &mut Connection,
    turns: usize,
    retry: bool,
    agent: Option<&mut dyn Agent>,
) -> rusqlite::Result<Rewound> {
    let offset = isize::try_from(turns.max(1)).unwrap_or(isize::MAX);
    let plan = plan_user_turn_rewind(db, &cli.session_id, -offset, retry)?;
    let rows = stored_rows(db, &cli.session_id)?;
    let live: Vec<_> = rows.iter().filter(|row| active(row)).collect();
    let cut = live
        .iter()
        .position(|row| id(row) == Some(plan.target()))
        .ok_or(rusqlite::Error::InvalidQuery)?;
    // Prevent a stale or partially reloaded CLI from rewinding newer turns.
    if live.len() != cli.history.len()
        || !live.iter().zip(&cli.history).all(|(a, b)| {
            a["role"] == b["role"]
                && a["content"] == b["content"]
                && a["tool_calls"] == b["tool_calls"]
        })
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let outcome = rewind_user_turn(db, plan)?;
    cli.history.truncate(cut);
    if let Some(agent) = agent {
        agent.set_last_flushed_index(cut);
        if !retry {
            agent.invalidate_system_prompt();
            let _ = agent.on_session_switch(&cli.session_id, "", false, "rewind");
        }
    }
    let text = undo_content_to_text(&outcome.live_view["content"]);
    Ok(Rewound {
        text: if retry { text.trim().to_string() } else { text },
        turns: outcome.turns_undone,
        messages: outcome.rewound_count,
    })
}

pub fn retry_last(
    cli: &mut Conversation,
    db: &mut Connection,
    agent: Option<&mut dyn Agent>,
) -> rusqlite::Result<String> {
    rewind(cli, db, 1, true, agent).map(|r| r.text)
}

pub fn undo_last(
    cli: &mut Conversation,
    db: &mut Connection,
    n: usize,
    agent: Option<&mut dyn Agent>,
) -> rusqlite::Result<Rewound> {
    rewind(cli, db, n, false, agent)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_DEFER_AGENT_STARTUP", InputType::Text, None),
        Input::new("AMATERAS_SESSION_SOURCE", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    ModelConfig {
        default,
        model,
        provider => "",
    }
}

crate::native::inputs::fields! {
    Message {
        timestamp,
    }
    Msg {
        content,
        role => "unknown",
        tool_calls || [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn undo_only_prefills_text() {
        let content = json!([{"type":"text","text":"a"},{"type":"image","text":"b"},{"type":"text","text":"c"}]);
        assert_eq!(undo_content_to_text(&content), "a\nc");
    }

    #[test]
    fn refused_rewind_keeps_history() {
        let mut cli = Conversation::default();
        cli.history.push(json!({"role":"user","content":"keep"}));
        let mut db = Connection::open_in_memory().unwrap();
        assert!(retry_last(&mut cli, &mut db, None).is_err());
        assert_eq!(cli.history.len(), 1);
    }
}
