//! Match holders by file identity as well as by absolute name. Do not
//! expose arguments or environment values in the operator diagnostic.
use super::common::{canonical, stat_db_file_identity};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}
pub fn sqlite_family(path: &Path) -> [PathBuf; 3] {
    [
        path.to_path_buf(),
        with_suffix(path, "-wal"),
        with_suffix(path, "-shm"),
    ]
}
pub fn canonical_sqlite_path(p: &Path) -> PathBuf {
    let name = p
        .to_str()
        .and_then(|v| v.strip_suffix(" (deleted)"))
        .map(Path::new)
        .unwrap_or(p);
    let abs = std::path::absolute(name).unwrap_or_else(|_| name.to_owned());
    #[cfg(windows)]
    {
        PathBuf::from(abs.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        abs
    }
}
pub fn read_proc_argv(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<_> = raw
        .split(|v| *v == 0)
        .filter(|v| !v.is_empty())
        .map(|v| String::from_utf8_lossy(v).into_owned())
        .collect();
    (!args.is_empty()).then_some(args)
}
pub fn describe_holder_pid(pid: u32) -> String {
    let program = fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .or_else(|| read_proc_argv(pid)?.first().map(PathBuf::from));
    let label = program
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|v| v.to_str())
        .unwrap_or("unknown")
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect::<String>();
    format!("PID {pid} ({label})")
}
fn is_agent(argv: &[String]) -> bool {
    argv.first()
        .and_then(|s| Path::new(s).file_stem())
        .and_then(|s| s.to_str())
        .is_some_and(|s| matches!(s, "amateras" | "amateras-agent" | "amateras-acp"))
}
fn flag<'a>(argv: &'a [String], names: &[&str]) -> Option<&'a str> {
    for (i, arg) in argv.iter().enumerate() {
        if arg == "--" {
            break;
        }
        if names.contains(&arg.as_str()) {
            return argv.get(i + 1).map(String::as_str);
        }
        if let Some((k, v)) = arg.split_once('=') {
            if names.contains(&k) {
                return Some(v);
            }
        }
    }
    None
}
pub fn scoped_to_other_home(argv: &[String], db: &Path) -> bool {
    let Some(home) = db.parent() else {
        return false;
    };
    if let Some(raw) = flag(argv, &["--amateras-home", "AMATERAS_HOME"]) {
        if Path::new(raw).is_absolute() {
            return !canonical(db).starts_with(canonical(Path::new(raw)));
        }
    }
    if let Some(profile) = flag(argv, &["--profile", "-p"]) {
        if home
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "profiles")
        {
            return home.file_name().is_some_and(|n| n != profile);
        }
    }
    false
}
pub(super) fn proc_pids() -> std::io::Result<Vec<u32>> {
    Ok(fs::read_dir("/proc")?
        .flatten()
        .filter_map(|ent| ent.file_name().to_str()?.parse().ok())
        .collect())
}
pub type Holder = (i64, String);
fn scan(path: &Path, own: bool) -> Vec<Holder> {
    let base = canonical(path);
    let watched = sqlite_family(&base);
    let identities = watched
        .iter()
        .filter_map(|p| stat_db_file_identity(p))
        .collect::<BTreeSet<_>>();
    let mut found = BTreeSet::new();
    let me = std::process::id();
    if cfg!(target_os = "macos") {
        match super::darwinfds::iter_darwin_fd_targets() {
            Ok(fds) => {
                for fd in fds {
                    if (fd.pid == me) == own
                        && (watched.contains(&canonical_sqlite_path(&fd.path))
                            || fd
                                .device
                                .zip(fd.inode)
                                .is_some_and(|id| identities.contains(&id)))
                    {
                        found.insert((fd.pid as i64, fd.path.display().to_string()));
                    }
                }
            }
            Err(_) => return vec![(-1, "uninspectable descriptor table".into())],
        }
    } else {
        let pids = if own {
            vec![me]
        } else if let Ok(p) = proc_pids() {
            p
        } else {
            return vec![(-1, "uninspectable process table".into())];
        };
        for pid in pids {
            if (pid == me) != own {
                continue;
            }
            let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
                if own
                    || read_proc_argv(pid)
                        .is_some_and(|a| is_agent(&a) && !scoped_to_other_home(&a, &base))
                {
                    found.insert((pid as i64, "uninspectable holder".into()));
                }
                continue;
            };
            for entry in entries.flatten() {
                let fd = entry.path();
                let Ok(target) = fs::read_link(&fd) else {
                    continue;
                };
                if watched.contains(&canonical_sqlite_path(&target))
                    || stat_db_file_identity(&fd).is_some_and(|id| identities.contains(&id))
                {
                    found.insert((pid as i64, target.display().to_string()));
                }
            }
        }
    }
    found.into_iter().collect()
}
pub fn foreign_state_db_holders(path: &Path) -> Vec<Holder> {
    scan(path, false)
}
pub fn in_process_state_db_holders(path: &Path) -> Vec<Holder> {
    scan(path, true)
}
pub fn held_store_refusal(path: &Path, command: &str) -> Option<String> {
    let holders = foreign_state_db_holders(path);
    if holders.is_empty() {
        return None;
    }
    let mut msg = format!(
        "Refusing amateras sessions {command} while {} may be in use.",
        path.display()
    );
    for (pid, name) in holders {
        let who = if pid > 0 {
            describe_holder_pid(pid as u32)
        } else {
            "incomplete holder scan".to_string()
        };
        let file = Path::new(&name)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        msg.push_str(&format!("\n{who}: {file}"));
    }
    Some(msg)
}
pub fn live_writer_holds_db(path: &Path) -> bool {
    if !foreign_state_db_holders(path).is_empty() || !in_process_state_db_holders(path).is_empty() {
        return true;
    }
    if !path.exists() {
        return false;
    }
    let probe = (|| -> rusqlite::Result<()> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::ZERO)?;
        db.execute_batch(
            "PRAGMA locking_mode=EXCLUSIVE;BEGIN IMMEDIATE;ROLLBACK;PRAGMA locking_mode=NORMAL",
        )
    })();
    probe.is_err()
}

pub fn matches_state_db_names(value: &str) -> bool {
    matches!(value, "state.db" | "state.db-wal" | "state.db-shm")
}

pub fn matches_python_short_options_with_operands(value: &str) -> bool {
    matches!(value, "Q" | "W" | "X")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        open_files,
    }
}

crate::native::inputs::required! {
    Info {
        pid,
    }
}
