//! Read-only standalone adapter. Profile hosts can supply their own policy and history.
use crate::hermes_cli::{
    approvals_suggest::{self, SuggestionHost},
    approvals_test,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    path::{Path, PathBuf},
};

type Output = Result<String, (i32, String)>;
const HELP:&str="Usage: amateras approvals <test|suggest> [options]\n  test     Explain a command or tool verdict without execution\n  suggest  Propose allowlist entries from approved history";

struct Local {
    config: Value,
    state: PathBuf,
    history: OnceCell<(PathBuf, Connection)>,
}
impl SuggestionHost for Local {
    fn configuration(&self) -> Result<Value, String> {
        Ok(self.config.clone())
    }
    fn history(&self, requested: Option<&Path>) -> Result<(String, &Connection), String> {
        let path = requested.unwrap_or(&self.state);
        if self.history.get().is_none() {
            if path.is_symlink() || !path.is_file() {
                return Err("expected a local session database".into());
            }
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| e.to_string())?;
            db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
                .map_err(|e| e.to_string())?;
            self.history
                .set((path.to_owned(), db))
                .map_err(|_| "history already bound")?;
        }
        let (bound, db) = self.history.get().ok_or("missing history")?;
        if bound != path {
            return Err("history path changed".into());
        }
        Ok((path.display().to_string(), db))
    }
}

/// Both actions return their original exit status. No command is executed.
pub fn dispatch(words: &[&str], host: &mut dyn SuggestionHost, schemas: &Value) -> Output {
    match words {
        [] | ["--help"] | ["-h"] => Ok(HELP.into()),
        ["test", args @ ..] => {
            let config = host.configuration().map_err(|e| (1, e))?;
            approvals_test::run(args, &config, schemas)
        }
        ["suggest", args @ ..] => approvals_suggest::run(args, host),
        _ => Err((1, HELP.into())),
    }
}

pub fn run(words: &[&str]) -> Output {
    if matches!(words, [] | ["--help"] | ["-h"]) {
        return Ok(HELP.into());
    }
    let home = crate::amateras_constants::get_amateras_home().map_err(|e| (1, e))?;
    let path = home.join("config.yaml");
    let help = matches!(words, ["suggest" | "test", "--help" | "-h"]);
    let config = if help {
        json!({})
    } else {
        if path.is_symlink() {
            return Err((1, "linked configuration requires a profile host".into()));
        }
        match std::fs::read_to_string(path) {
            Ok(raw) if raw.trim().is_empty() => json!({}),
            Ok(raw) => {
                serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).map_err(|_| {
                    (
                        1,
                        "non-JSON YAML requires the profile configuration host".to_owned(),
                    )
                })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err((1, e.to_string())),
        }
    };
    let mut local = Local {
        config,
        state: home.join("state.db"),
        history: OnceCell::new(),
    };
    dispatch(words, &mut local, &Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_preview_does_not_open_the_history() {
        let mut host = Local {
            config: json!({"approvals":{"tools":{"send":"deny"}}}),
            state: PathBuf::new(),
            history: OnceCell::new(),
        };
        let error = dispatch(
            &["test", "--tool", "send", "--json"],
            &mut host,
            &Value::Null,
        )
        .unwrap_err();
        assert_eq!(error.0, 3);
        assert!(host.history.get().is_none());
        assert!(dispatch(&["suggest", "--help"], &mut host, &Value::Null).is_ok());
        assert!(host.history.get().is_none());
    }
}
