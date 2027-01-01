//! Only a dedicated, isolated profile can be selected.
use std::path::{Path, PathBuf};
pub const DISK_CACHE_BYTES: usize = 256 * 1024 * 1024;
pub fn profile_dir(state: &Path) -> PathBuf {
    state.join("browser-profile")
}
pub fn is_headless_shell(exe: &Path) -> bool {
    exe.file_name().is_none_or(|s| {
        s.to_string_lossy()
            .to_ascii_lowercase()
            .contains("headless")
    }) || exe.to_string_lossy().contains("headless_shell")
}
pub fn executable<'a>(
    explicit: Option<&'a Path>,
    managed: Option<&'a Path>,
    system: Option<&'a Path>,
    prefer_system: bool,
    approved: impl Fn(&Path) -> bool,
) -> Option<&'a Path> {
    let choices = if prefer_system {
        [explicit, system, managed]
    } else {
        [explicit, managed, system]
    };
    choices
        .into_iter()
        .flatten()
        .find(|p| p.is_absolute() && !is_headless_shell(p) && approved(p))
}
pub fn dock_argv(exe: &Path, state: &Path) -> Option<Vec<String>> {
    if !exe.is_absolute() || !state.is_absolute() || is_headless_shell(exe) {
        return None;
    }
    let exe = exe.to_str()?;
    let dir = profile_dir(state);
    let dir = dir.to_str()?;
    if exe.chars().chain(dir.chars()).any(char::is_control) {
        return None;
    }
    Some(vec![
        exe.into(),
        format!("--user-data-dir={dir}"),
        "--remote-debugging-port=0".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--test-type".into(),
        format!("--disk-cache-size={DISK_CACHE_BYTES}"),
    ])
}
pub fn dock_exec_line(exe: &Path, state: &Path) -> Option<String> {
    let mut line = String::from("Exec=");
    for (index, arg) in dock_argv(exe, state)?.iter().enumerate() {
        if index != 0 {
            line.push(' ');
        }
        line.push('"');
        for c in arg.chars() {
            if ['"', '$', '`', '\\'].contains(&c) {
                line.push_str("\\\\");
            }
            if c == '\\' {
                line.push('\\');
            }
            if c == '%' {
                line.push('%');
            }
            line.push(c);
        }
        line.push('"');
    }
    Some(line)
}

crate::native::inputs::selectors! {
    @module membership;
    Exe {
        headless_shell ["headless_shell"],
    }
}
