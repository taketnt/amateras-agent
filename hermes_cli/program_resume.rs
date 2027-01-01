//! OSC 7577 program resume state for one local terminal pane.
use crate::persistence::sqlite::conversation::_store::sessions::get_session;
use rusqlite::Connection;
use std::{path::Path, sync::Mutex};

const SAFE: &str = "--safe-mode";
const IGNORE: &str = "--ignore-user-config";

pub fn bypass_flags(safe_mode: bool, ignore_user_config: bool) -> &'static [&'static str] {
    if safe_mode {
        &[SAFE]
    } else if ignore_user_config {
        &[IGNORE]
    } else {
        &[]
    }
}

/// Resolved once by the launcher. fresh_root is the default root after removing
/// AMATERAS_HOME and AMATERAS_DATA_DIR_SUFFIX from a copy of its environment.
pub struct Launch<'a> {
    pub launcher: &'a str,
    pub home: &'a Path,
    pub default_root: &'a Path,
    pub fresh_root: &'a Path,
    pub profile: &'a str,
    pub tui_gateway_url: Option<&'a str>,
    pub safe_mode: bool,
    pub ignore_user_config: bool,
}

fn valid_command(arg: &str) -> bool {
    let bytes = arg.as_bytes();
    !arg.is_empty()
        && !arg.chars().any(char::is_control)
        && (arg.starts_with('/')
            || arg.starts_with("\\\\")
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'/' | b'\\'))
            || (!arg.contains(['/', '\\']) && !arg.starts_with('-')))
}

pub fn resume_argv_prefix(
    launch: &Launch<'_>,
    surface: &str,
    flags: &[&str],
) -> Option<Vec<String>> {
    if launch
        .tui_gateway_url
        .is_some_and(|url| !url.trim().is_empty())
        || !valid_command(launch.launcher)
        || !matches!(surface, "cli" | "tui")
        || launch.default_root.canonicalize().ok()? != launch.fresh_root.canonicalize().ok()?
    {
        return None;
    }
    let name = launch.profile;
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if name.len() > 64
        || !name.bytes().next().is_some_and(valid)
        || !name.bytes().all(|b| valid(b) || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let selected = if name == "default" {
        launch.default_root.to_owned()
    } else {
        launch.default_root.join("profiles").join(name)
    };
    if !selected.is_dir() || selected.canonicalize().ok()? != launch.home.canonicalize().ok()? {
        return None;
    }
    let mut prefix = vec![
        launch.launcher.to_owned(),
        "-p".into(),
        name.into(),
        format!("--{surface}"),
    ];
    prefix.extend(flags.iter().map(|s| (*s).to_owned()));
    if !flags.contains(&SAFE) && !flags.contains(&IGNORE) {
        prefix.extend(
            bypass_flags(launch.safe_mode, launch.ignore_user_config)
                .iter()
                .map(|s| (*s).to_owned()),
        );
    }
    Some(prefix)
}

pub fn resume_argv(
    launch: &Launch<'_>,
    session_id: Option<&str>,
    surface: &str,
    flags: &[&str],
) -> Option<Vec<String>> {
    let mut argv = resume_argv_prefix(launch, surface, flags)?;
    if let Some(id) = session_id.filter(|id| !id.is_empty()) {
        argv.extend(["--resume".to_owned(), id.to_owned()]);
    } else if argv.iter().any(|arg| arg == SAFE || arg == IGNORE) {
        return None;
    }
    Some(argv)
}

pub fn session_saved(db: Option<&Connection>, id: &str) -> bool {
    db.is_some_and(|db| matches!(get_session(db, id), Ok(Some(_))))
}

/// The terminal owns its token, OSC encoding and local output. Return false on
/// encoding failure. No command or token is sent to an external transport.
pub trait Terminal {
    fn token_available(&self) -> bool;
    fn report(&mut self, argv: &[String]) -> bool;
    fn clear(&mut self);
}

struct State<T> {
    terminal: T,
    last: Option<Vec<String>>,
    closed: bool,
}

impl<T: Terminal> State<T> {
    fn send_clear(&mut self) {
        if self.last.take().is_some() {
            self.terminal.clear();
        }
    }
}

pub struct ProgramResumeReporter<T>(Mutex<State<T>>);

impl<T: Terminal> ProgramResumeReporter<T> {
    pub fn new(terminal: T) -> Self {
        Self(Mutex::new(State {
            terminal,
            last: None,
            closed: false,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State<T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn active(&self) -> bool {
        let state = self.lock();
        !state.closed && state.terminal.token_available()
    }

    pub fn reported(&self) -> bool {
        self.lock().last.is_some()
    }

    /// Resolve the current session under the same lock as the write, including
    /// forced reports on terminal resume. A close cannot be overtaken.
    pub fn sync(&self, resolve: impl FnOnce() -> Option<Vec<String>>, force: bool) {
        let mut state = self.lock();
        if state.closed || !state.terminal.token_available() {
            return;
        }
        let Some(argv) = resolve() else {
            state.send_clear();
            return;
        };
        if !force && state.last.as_ref() == Some(&argv) {
            return;
        }
        let valid = argv.len() <= 64
            && argv.first().is_some_and(|s| valid_command(s))
            && !argv.iter().any(|s| s.chars().any(char::is_control));
        if valid && state.terminal.report(&argv) {
            state.last = Some(argv);
        } else {
            state.send_clear();
        }
    }

    pub fn clear(&self) {
        let mut state = self.lock();
        if !state.closed {
            state.closed = true;
            if state.terminal.token_available() {
                state.send_clear();
            }
        }
    }

    pub fn keep(&self) {
        self.lock().closed = true;
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Launch {
        ignore_user_config,
        safe_mode,
    }
}

crate::native::inputs::checks! {
    Launch {
        has_safe_mode ["safe_mode"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pane(usize, usize);
    impl Terminal for Pane {
        fn token_available(&self) -> bool {
            true
        }
        fn report(&mut self, _: &[String]) -> bool {
            self.0 += 1;
            true
        }
        fn clear(&mut self) {
            self.1 += 1;
        }
    }

    #[test]
    fn deduplicates_replays_and_clears_invalid_replacements() {
        let reporter = ProgramResumeReporter::new(Pane::default());
        let command = || Some(vec!["amateras".into()]);
        reporter.sync(command, false);
        reporter.sync(command, false);
        reporter.sync(command, true);
        reporter.sync(|| Some(vec!["bad\n".into()]), false);
        assert!(!reporter.reported());
        reporter.sync(command, false);
        reporter.clear();
        reporter.sync(|| panic!(), true);
        let state = reporter.lock();
        assert_eq!((state.terminal.0, state.terminal.1), (3, 2));
    }

    #[test]
    fn bypass_requires_a_session_and_attached_launch_never_resumes_locally() {
        let root = std::env::temp_dir();
        let mut launch = Launch {
            launcher: "amateras",
            home: &root,
            default_root: &root,
            fresh_root: &root,
            profile: "default",
            tui_gateway_url: None,
            safe_mode: true,
            ignore_user_config: true,
        };
        assert!(resume_argv(&launch, None, "cli", &[]).is_none());
        let args = resume_argv(&launch, Some("s"), "cli", &[]).unwrap();
        assert_eq!(
            args,
            ["amateras", "-p", "default", "--cli", SAFE, "--resume", "s"]
        );
        launch.tui_gateway_url = Some("attached");
        assert!(resume_argv(&launch, Some("s"), "tui", &[]).is_none());
    }
}
