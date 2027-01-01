//! Profile-local status counters. Account endpoints are never queried.
use super::{
    session_transcript::load_transcript,
    session_usage::{snapshot_usage, usage_stats},
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

pub const HISTORY_UNREADABLE: &str = "gateway.shared.history_unreadable";
pub const LIST_CAP: usize = 12;
pub fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.
    } else {
        (used as f64 / total as f64 * 100.).min(100.)
    }
}
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.into();
    }
    if n <= 3 {
        return ".".repeat(n);
    }
    format!("{}...", s.chars().take(n - 3).collect::<String>())
}
pub fn transcript_estimate(
    db: &Connection,
    sid: &str,
    estimate: impl FnOnce(&[Value]) -> usize,
) -> Result<(usize, usize), &'static str> {
    let msgs: Vec<_> = load_transcript(db, sid)
        .map_err(|_| HISTORY_UNREADABLE)?
        .into_iter()
        .filter(|m| {
            matches!(m["role"].as_str(), Some("assistant" | "user"))
                && !m["content"].is_null()
                && m["content"] != ""
        })
        .collect();
    Ok((estimate(&msgs), msgs.len()))
}
pub fn model_route(
    live: &Value,
    overrides: &Value,
    persisted: &Value,
    row: &Value,
    defaults: &Value,
) -> Value {
    let routes = [live, overrides, persisted, row, defaults];
    let Some(model) = routes
        .iter()
        .find_map(|r| r["model"].as_str().map(str::trim).filter(|s| !s.is_empty()))
    else {
        return Value::Null;
    };
    let provider = routes
        .iter()
        .filter(|r| r["model"].as_str().is_some_and(|s| s.trim() == model))
        .find_map(|r| {
            r["provider"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    json!({"model":model,"provider":provider})
}
pub fn status(
    db: &Connection,
    sid: &str,
    agent: Option<&Value>,
    children: usize,
    anchored: Option<i64>,
) -> rusqlite::Result<Value> {
    let live = agent.map(|a| usage_stats(a, children, anchored));
    let usage = snapshot_usage(db, sid, live.as_ref())?;
    let admission=db.query_row("SELECT status FROM session_admissions WHERE target_session_id=? AND status IN ('started','unknown') ORDER BY seq DESC LIMIT 1",
        [sid],|r|r.get::<_,String>(0)).optional()?;
    Ok(json!({"session_id":sid,"usage":usage,"admission":admission,"active_subagents":children}))
}
pub fn capped_rows(rows: &[Value], redact: impl Fn(&str) -> String) -> Value {
    let visible=rows.iter().take(LIST_CAP).map(|r|{
        let title=["goal","title","command"].iter().find_map(|k|r[*k].as_str()).unwrap_or("");
        json!({"id":r["id"],"status":r["status"],"title":clip(&redact(title),100),"elapsed_s":r["elapsed_s"]})
    }).collect::<Vec<_>>();
    json!({"rows":visible,"remaining":rows.len().saturating_sub(LIST_CAP)})
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("MATRIX_SESSION_SCOPE", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    UserConfig {
        model => {},
    }
    ModelCfg {
        provider,
    }
    Config {
        privacy,
    }
}

crate::native::records::labels! {
    pub enum AccountView {
        Open => "open",
        Owner => "owner",
        Withheld => "withheld",
    }
}

crate::native::inputs::fields! {
    Payload {
        categories || [],
        estimated_total || 0,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    PersistedRoute {
        model,
    }
    Runtime {
        provider,
    }
    SessionRow {
        model,
    }
}

crate::native::inputs::required! {
    Child {
        task_index,
    }
    Fields {
        agent_running,
        created,
        last_activity,
        model,
        provider,
        session_id,
        title,
        tokens,
    }
    Row {
        elapsed,
        model,
        session_id,
        session_key,
        state,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ActiveOverride {
        base_url,
        model,
        provider,
    }
    Cat {
        id || "",
        label,
        tokens || 0,
    }
    Child {
        current_tool,
        seconds_since_activity,
        task_index,
    }
    Config {
        privacy,
    }
    ModelCfg {
        provider,
    }
    Privacy {
        private_account_usage,
    }
    Proc {
        command => "",
        uptime_seconds => 0,
    }
    Rt {
        model,
        provider,
    }
    UserConfig {
        model => {},
    }
}
