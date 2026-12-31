//! Resume preparation. Directory changes, imports and worktree restoration are
//! explicit operations of the launching host, never process-global mutations here.
use crate::terminal_backends::local::msys_drive_to_windows;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, (i32, String)>;

#[derive(Default)]
pub struct ResumeArgs {
    pub in_dir: Option<String>,
    pub resume: Option<String>,
    pub no_restore_cwd: bool,
    pub worktree: bool,
}

pub trait ResumeHost {
    fn user_home(&self) -> Option<PathBuf>;
    fn cwd(&self) -> PathBuf;
    fn terminal_cwd(&self) -> Option<&str>;
    fn is_dir(&self, dir: &Path) -> bool;
    /// Enter the authorized directory and optionally pin TERMINAL_CWD there.
    fn enter(&mut self, dir: &Path, refresh_terminal: bool) -> std::result::Result<(), String>;
    fn pick(&mut self, source: &str) -> Option<PathBuf>;
    fn import(&mut self, source: &str, path: &Path) -> std::result::Result<String, String>;
    fn restore(&mut self, session_id: &str) -> std::result::Result<Option<PathBuf>, String>;
}

pub fn apply_in_dir(args: &mut ResumeArgs, host: &mut dyn ResumeHost) -> Result<()> {
    let Some(raw) = args.in_dir.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let mut path = if cfg!(windows) {
        PathBuf::from(msys_drive_to_windows(raw))
    } else {
        PathBuf::from(raw)
    };
    if let (Ok(rest), Some(home)) = (path.strip_prefix("~"), host.user_home()) {
        path = home.join(rest);
    }
    let absolute = host.cwd().join(path);
    let mut target = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                target.pop();
            }
            _ => target.push(component),
        }
    }
    if !target.is_absolute() || !host.is_dir(&target) {
        return Err((1, format!("Error: --in directory not found: {raw}")));
    }
    let refresh = host.terminal_cwd().is_some_and(|cwd| {
        !cwd.trim_matches(super::input_sanitize::whitespace)
            .is_empty()
    });
    host.enter(&target, refresh)
        .map_err(|e| (1, format!("Error: cannot enter --in directory {raw}: {e}")))?;
    args.no_restore_cwd = true;
    Ok(())
}

pub fn import_foreign_resume(args: &mut ResumeArgs, host: &mut dyn ResumeHost) -> Result<String> {
    let name = args
        .resume
        .as_deref()
        .unwrap_or_default()
        .trim_matches(super::input_sanitize::whitespace)
        .to_lowercase();
    let source = match name.as_str() {
        "@claude" => "claude",
        "@codex" => "codex",
        _ => return Ok(String::new()),
    };
    let file = host.pick(source).ok_or_else(|| (1, String::new()))?;
    let id = host
        .import(source, &file)
        .map_err(|e| (1, format!("Error: {e}")))?;
    let msg = format!("✓ Imported as {id} — resuming it now.\n  (later: amateras --resume {id})");
    args.resume = Some(id);
    Ok(msg)
}

pub fn recreate_resumed_tui_worktree(
    args: &ResumeArgs,
    host: &mut dyn ResumeHost,
) -> Result<String> {
    let Some(id) = args
        .resume
        .as_deref()
        .filter(|s| !s.is_empty() && !args.worktree)
    else {
        return Ok(String::new());
    };
    let restored = host.restore(id).map_err(|e| (1, format!("Error: {e}")))?;
    Ok(restored
        .map(|p| format!("↪ recreated the session's worktree: {}", p.display()))
        .unwrap_or_default())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(PathBuf);

    impl ResumeHost for Fake {
        fn cwd(&self) -> PathBuf {
            self.0.clone()
        }
        fn user_home(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }
        fn terminal_cwd(&self) -> Option<&str> {
            Some("old")
        }
        fn is_dir(&self, dir: &Path) -> bool {
            dir.ends_with("new")
        }
        fn enter(&mut self, dir: &Path, refresh: bool) -> std::result::Result<(), String> {
            assert!(refresh);
            self.0 = dir.to_owned();
            Ok(())
        }
        fn pick(&mut self, source: &str) -> Option<PathBuf> {
            (source == "codex").then(|| self.0.join("history"))
        }
        fn import(&mut self, _: &str, _: &Path) -> std::result::Result<String, String> {
            Ok("imported".into())
        }
        fn restore(&mut self, _: &str) -> std::result::Result<Option<PathBuf>, String> {
            Ok(Some(self.0.clone()))
        }
    }

    #[test]
    fn pin_then_resume() {
        let mut host = Fake(std::env::temp_dir());
        let mut args = ResumeArgs {
            in_dir: Some("~/old/../new".into()),
            resume: Some(" @Codex ".into()),
            ..Default::default()
        };
        apply_in_dir(&mut args, &mut host).unwrap();
        assert!(args.no_restore_cwd);
        import_foreign_resume(&mut args, &mut host).unwrap();
        assert_eq!(args.resume.as_deref(), Some("imported"));
        assert!(recreate_resumed_tui_worktree(&args, &mut host)
            .unwrap()
            .contains("new"));
        args.worktree = true;
        assert!(recreate_resumed_tui_worktree(&args, &mut host)
            .unwrap()
            .is_empty());
    }
}
