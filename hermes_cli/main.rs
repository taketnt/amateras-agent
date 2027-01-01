//! CLI session selection. Looking up a name never creates a session or calls a model.
use super::{chat_launch::print_exit_summary, terminal_breadcrumbs};
use crate::{
    agent::session_source::CLI_FAMILY_SOURCES,
    amateras_constants::{get_amateras_home, state_db},
    persistence::{
        conversation::lineage::LineageRepository,
        core::identity::SessionId,
        sqlite::{
            _holder::StoreHolder,
            conversation::{
                _store::{
                    sessions::resolve_session_id, sql_common::sql_session_last_active,
                    titles::resolve_session_by_title,
                },
                lineage::SQLiteLineageRepository,
                sessions::connect,
            },
        },
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

/// Explicit selectors take precedence even when the terminal is redirected.
/// Read the profile only for an implicit interactive launch.
pub fn wants_tui_early(
    cli: bool,
    tui: bool,
    terminal: bool,
    configured: impl FnOnce() -> bool,
) -> bool {
    !cli && (tui || (terminal && configured()))
}

pub fn configured_tui() -> bool {
    get_amateras_home()
        .and_then(|home| super::config_backend::read_config_doc(&home))
        .is_ok_and(|doc| {
            doc["display"]["interface"]
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("tui"))
        })
}

fn workspace(cwd: &Path) -> String {
    let root = cwd
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(cwd);
    root.to_string_lossy().into_owned()
}

fn terminal_config() -> Value {
    // Unreadable or unsupported profile configuration must not enable a
    // terminal history write that the user may have disabled.
    let disabled = || json!({"session":{"terminal_continue":false}});
    let Ok(home) = get_amateras_home() else {
        return disabled();
    };
    if super::config_backend::user_config_ignored() {
        return disabled();
    }
    super::config_backend::read_config_doc(&home).unwrap_or_else(|_| disabled())
}

fn available(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND archived=0 AND hidden=0)",
        [id],
        |row| row.get(0),
    )
}

fn tip(db: &Connection, id: String) -> rusqlite::Result<Option<String>> {
    let current = SQLiteLineageRepository::new(db).tip(SessionId(id))?.0;
    Ok(available(db, &current)?.then_some(current))
}

fn named(db: &Connection, name: &str) -> rusqlite::Result<Option<String>> {
    let exact = db
        .query_row("SELECT id FROM sessions WHERE id=?", [name], |row| {
            row.get::<_, String>(0)
        })
        .optional()?;
    let id = if exact.is_some() {
        exact
    } else if let Some(title) = resolve_session_by_title(db, name)? {
        Some(title)
    } else if name.starts_with("local-") {
        resolve_session_id(db, name)?
    } else {
        None
    };
    match id {
        Some(id) => tip(db, id),
        None => Ok(None),
    }
}

fn latest(
    db: &Connection,
    scope: Option<&str>,
    terminal: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    if let Some(id) = terminal {
        if let Some(found) = tip(db, id.to_owned())? {
            return Ok(Some(found));
        }
    }
    // Legacy native sessions have a NULL source. Never select a bot or worker
    // conversation as the fallback for a terminal.
    let activity = sql_session_last_active("s");
    let id = db
        .query_row(
            &format!(
                "SELECT id FROM sessions s
         WHERE archived=0 AND hidden=0 AND row_count>0
           AND (source IN (?1,?2) OR (source IS NULL AND created_source IS NULL))
         ORDER BY CASE WHEN workspace_key=?3 THEN 0 ELSE 1 END,
                  {activity} DESC, s.rowid DESC LIMIT 1"
            ),
            params![CLI_FAMILY_SOURCES[0], CLI_FAMILY_SOURCES[1], scope],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    match id {
        Some(id) => tip(db, id),
        None => Ok(None),
    }
}

/// A bare --continue prefers this terminal. --resume latest is workspace scoped.
pub fn resolve_resume(name: Option<&str>, continuing: bool) -> Result<String, String> {
    let path = state_db(false)?;
    let holder = StoreHolder::open_read_only(&path).map_err(|e| e.to_string())?;
    let scope = std::env::current_dir().ok().map(|p| workspace(&p));
    let crumb =
        if continuing && name.is_none() && terminal_breadcrumbs::is_enabled(&terminal_config()) {
            terminal_breadcrumbs::read_breadcrumb()
        } else {
            None
        };
    holder
        .read(|db| match name {
            Some("latest") if !continuing => latest(db, scope.as_deref(), None),
            Some(name) if !name.trim().is_empty() => named(db, name),
            None if continuing => latest(
                db,
                scope.as_deref(),
                crumb.as_ref().and_then(|v| v["session_id"].as_str()),
            ),
            _ => Ok(None),
        })
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no matching active session".into())
}

/// Save only after the turn committed. Summary output is separate from JSONL.
pub fn finish_cli_session(id: &str, report: bool) {
    let Ok(path) = state_db(false) else { return };
    let Ok(db) = connect(&path, false) else {
        return;
    };
    let cwd = std::env::current_dir().ok();
    let key = cwd.as_deref().map(workspace);
    let cwd_text = cwd.as_ref().map(|p| p.to_string_lossy().into_owned());
    if db
        .execute(
            "UPDATE sessions SET workspace_key=coalesce(workspace_key,?2),
         cwd=coalesce(cwd,?3),source=coalesce(source,'cli')
         WHERE id=?1 AND archived=0 AND hidden=0 AND phase='complete'
           AND (source IN ('cli','oneshot') OR (source IS NULL AND created_source IS NULL))",
            params![id, key, cwd_text],
        )
        .ok()
        != Some(1)
    {
        return;
    }
    terminal_breadcrumbs::write_breadcrumb(id, cwd.as_deref(), &terminal_config());
    if report {
        print_exit_summary(&db, id, "amateras", "", None, |line| eprintln!("{line}"));
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_DISABLE_FAST_CHAT_LAUNCH", InputType::Text, None),
        Input::new("AMATERAS_GATEWAY_NO_SUPERVISE", InputType::Flag, None),
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("AMATERAS_INFERENCE_PROVIDER", InputType::Text, None),
        Input::new("AMATERAS_S6_SUPERVISED_CHILD", InputType::Text, None),
        Input::new("AMATERAS_SUPERVISED_CHILD", InputType::Text, None),
        Input::new("AMATERAS_TERMUX_DISABLE_FAST_CLI", InputType::Text, None),
        Input::new("AMATERAS_TERMUX_FORCE_SKILLS_SYNC", InputType::Text, None),
        Input::new("AMATERAS_TERMUX_PREFETCH_UPDATES", InputType::Text, None),
        Input::new("INVOCATION_ID", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    EarlySecCfg {
        redact_secrets,
    }
    EarlyNetCfg {
        force_ipv4,
    }
    Cfg {
        model,
    }
    Config {
        model,
        security,
        providers,
    }
    ModelCfg {
        provider,
        api_key,
    }
    SecurityCfg {
        allow_data_training_tiers_noninteractive,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        base_url => "",
        name => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CmdInfo {
        description => "",
        handler_fn,
    }
    Raw {
        display => {},
    }
}

crate::native::inputs::required! {
    CmdInfo {
        handler_fn,
        help,
        name,
        setup_fn,
    }
    Result {
        failed,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Ps {
        python3_xx ["python3.xx"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    Check {
        prefix ["PREFIX"] => "",
        termux_version ["TERMUX_VERSION"],
    }
    Config {
        model,
        providers,
        security,
    }
    Disp {
        interface,
    }
    Info {
        provider_key => "",
    }
    SecurityCfg {
        allow_data_training_tiers_noninteractive,
    }
    St {
        needs_refresh,
    }
    Status {
        key_source,
    }
}

crate::native::inputs::edits! {
    Passthrough {
        pop_resume remove ["resume"],
    }
}

crate::native::inputs::checks! {
    CmdInfo {
        handler_fn_is_not_null ["handler_fn"] ne => null,
    }
    SecurityCfg {
        allow_data_training_tiers_noninteractive_is_true ["allow_data_training_tiers_noninteractive"] eq => true,
    }
    Status {
        key_source_is_not_keyless ["key_source"] ne => "keyless",
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        default_field_strip ["default"] trim false true => "",
        provider_strip ["provider"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn terminal_then_workspace_then_mru_excludes_bots_and_archives() {
        let root = std::env::temp_dir().join(format!("amateras-resume-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let db = connect(&root.join("state.db"), true).unwrap();
        db.execute_batch(
            "INSERT INTO sessions(id,revision,phase,row_count,todos,title,workspace_key,source,updated_at,archived)
             VALUES ('a',0,'complete',1,'{}','First','ws','cli',1,0),
                    ('b',0,'complete',1,'{}','Second','other','oneshot',2,0),
                    ('c',0,'complete',1,'{}','Bot','ws','slack',3,0),
                    ('d',0,'complete',1,'{}','Archived','ws','cli',4,1);"
        ).unwrap();
        assert_eq!(named(&db, "First").unwrap().as_deref(), Some("a"));
        assert_eq!(named(&db, "d").unwrap(), None);
        assert_eq!(
            latest(&db, Some("ws"), Some("b")).unwrap().as_deref(),
            Some("b")
        );
        assert_eq!(
            latest(&db, Some("ws"), Some("missing")).unwrap().as_deref(),
            Some("a")
        );
        assert_eq!(
            latest(&db, Some("elsewhere"), None).unwrap().as_deref(),
            Some("b")
        );
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }
}
