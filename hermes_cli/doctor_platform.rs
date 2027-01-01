//! Read-only platform checks. File inspection is separate from the snapshot renderer.
use super::doctor_report::{Finding, Report};
use super::sqlite_runtime::is_sqlite_wal_reset_vulnerable;
use super::sqlite_safe_read::{has_live_connection, read_header_bytes_preopen};
use std::path::Path;

pub fn journal_mode(header: &[u8]) -> Result<&'static str, &'static str> {
    if header.is_empty() {
        return Err("file is empty");
    }
    if header.len() < 20 || !header.starts_with(b"SQLite format 3\0") {
        return Err("file is not a database");
    }
    match header[18] {
        1 => Ok("rollback"),
        2 => Ok("wal"),
        _ => Err("unrecognized file-format version"),
    }
}

pub fn read_journal_mode(path: &Path) -> Result<&'static str, &'static str> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected local database file");
    }
    match read_header_bytes_preopen(path, 20) {
        Some(header) => journal_mode(&header),
        None if has_live_connection(path) => Err("database is open in this process"),
        None => Err("file could not be read"),
    }
}

pub fn dir_on_path(directory: &Path, path: &std::ffi::OsStr) -> bool {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let target = canonical(directory);
    std::env::split_paths(path).any(|p| !p.as_os_str().is_empty() && canonical(&p) == target)
}

#[derive(Default)]
pub struct Database {
    pub wal: Option<bool>,
    pub network_fs: bool,
    pub cross_vm: bool,
    pub holders: Option<usize>,
}

#[derive(Default)]
pub struct PlatformFacts {
    pub sqlite_version: Vec<u32>,
    pub databases: Vec<Database>,
    pub configured_delete: bool,
    pub ca_certificates: Option<bool>,
    pub systemd_user_service: bool,
    pub linger: Option<bool>,
    pub s6: bool,
    pub gateway_slots: usize,
    pub host_gateway: Option<bool>,
    pub launcher_on_path: Option<bool>,
    pub windows_autostart: Option<bool>,
    pub macos_disk_access: Option<bool>,
    pub outstanding_advisories: usize,
}

pub fn check_platform(r: &mut Report, facts: &PlatformFacts) -> Finding {
    let mut f = Finding::default();
    if facts.outstanding_advisories > 0 {
        r.check_warn(
            "Outstanding security advisories",
            &facts.outstanding_advisories.to_string(),
        );
        f.manual_issues
            .push("Review outstanding security advisories".into());
    }
    for (label, flag) in [
        ("CA certificates", facts.ca_certificates),
        ("Launcher on PATH", facts.launcher_on_path),
        ("Windows gateway autostart", facts.windows_autostart),
        ("macOS full disk access", facts.macos_disk_access),
    ] {
        if let Some(ok) = flag {
            r.check_bool(ok, (label, ""), (label, "unavailable"), false);
        }
    }
    if facts.s6 {
        match facts.host_gateway {
            Some(true) => r.check_ok("Host gateway", "active"),
            Some(false) if facts.gateway_slots > 0 => r.fail_and_issue(
                "No host gateway",
                "profiles are not served",
                "Review the host gateway owner",
                &mut f.manual_issues,
            ),
            _ => r.check_info("No verified host gateway"),
        }
    } else if facts.systemd_user_service {
        match facts.linger {
            Some(true) => r.check_ok("Systemd linger enabled", ""),
            Some(false) => {
                r.check_warn("Systemd linger disabled", "gateway may stop after logout");
                f.manual_issues
                    .push("Review systemd linger for the gateway service".into());
            }
            None => r.check_warn("Systemd linger", "not verified"),
        }
    }
    let vulnerable =
        !facts.sqlite_version.is_empty() && is_sqlite_wal_reset_vulnerable(&facts.sqlite_version);
    let mut exposed = 0;
    for (index, db) in facts.databases.iter().enumerate() {
        let label = format!("Database {}", index + 1);
        match db.wal {
            None => r.check_warn(&label, "journal mode unverified"),
            Some(false) => r.check_ok(&label, "rollback journal"),
            Some(true) => {
                if susceptible(db, facts.configured_delete) {
                    r.check_warn(&label, "WAL mode requires offline review");
                    if let Some(n) = db.holders {
                        r.check_info(&format!("{n} processes holding the database"));
                    }
                } else {
                    r.check_ok(&label, "WAL mode");
                }
                if vulnerable {
                    exposed += 1;
                }
            }
        }
    }
    if exposed > 0 {
        r.check_warn("SQLite WAL reset exposure", &exposed.to_string());
        f.manual_issues
            .push("Upgrade SQLite before using WAL databases".into());
    }
    f
}

fn susceptible(db: &Database, delete: bool) -> bool {
    delete || db.network_fs || db.cross_vm
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("PATH", InputType::Text, None),
        Input::new("PREFIX", InputType::Text, None),
        Input::new("SHELL", InputType::Text, None),
        Input::new("TERMUX_VERSION", InputType::Text, None),
        Input::new("XDG_CONFIG_HOME", InputType::Text, None),
        Input::new("ZDOTDIR", InputType::Text, None),
    ]
};

pub fn matches_declarations(value: &str) -> bool {
    matches!(value, "export" | "declare" | "typeset" | "readonly")
}

pub fn matches_command_leaders(value: &str) -> bool {
    matches!(
        value,
        "!" | "{"
            | "if"
            | "elif"
            | "then"
            | "else"
            | "do"
            | "while"
            | "until"
            | "time"
            | "and"
            | "or"
            | "not"
            | "begin"
    )
}

crate::native::patterns::compiled!(COMMAND_SEPARATOR_PATTERN, r#"[;&|(){}`]"#);

crate::native::patterns::compiled!(SUBSTITUTION_PATTERN, r#"\$\([^()]*\)|`[^`]*`"#);

crate::native::patterns::compiled!(ASSIGNMENT_WORD_PATTERN, r#"\A(?:[A-Za-z_]\w*\+?=)"#);

crate::native::patterns::compiled!(
    DECLARATION_ARGUMENT_PATTERN,
    r#"\A(?:-\S*|[A-Za-z_]\w*(?:\+?=.*)?)\z"#
);

crate::native::patterns::compiled!(REDIRECTION_PATTERN, r#"\A(?:\d*[<>]+(.*))\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        commands,
    }
}

crate::native::inputs::required! {
    Variables {
        home ["HOME"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_header_modes() {
        let mut bytes = b"SQLite format 3\0\0\0\x02\x02".to_vec();
        assert_eq!(journal_mode(&bytes), Ok("wal"));
        bytes[18] = 1;
        assert_eq!(journal_mode(&bytes), Ok("rollback"));
        assert!(journal_mode(&bytes[..19]).is_err());
        assert!(journal_mode(&[0; 20]).is_err());
    }

    #[test]
    fn s6_does_not_require_linger() {
        let facts = PlatformFacts {
            s6: true,
            systemd_user_service: true,
            linger: Some(false),
            ..Default::default()
        };
        assert_eq!(
            check_platform(&mut Report::default(), &facts),
            Finding::default()
        );
    }
}
