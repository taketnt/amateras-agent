//! Static Windows hardline checks. A preview is recognized only if each
//! guarded command ends with its own unambiguous preview switch.
use super::wrappers::{segments, Segment};
fn guarded(name: &str) -> bool {
    matches!(name, "clear-disk" | "restart-computer" | "stop-computer")
}
fn remove(name: &str) -> bool {
    matches!(
        name,
        "remove-item" | "ri" | "rm" | "rd" | "rmdir" | "del" | "erase"
    )
}
fn preview(s: &Segment) -> bool {
    let args = s.args();
    guarded(&s.program())
        && args
            .last()
            .is_some_and(|v| v.eq_ignore_ascii_case("-whatif"))
        && args
            .iter()
            .filter(|a| a.to_ascii_lowercase().starts_with("-whatif"))
            .count()
            == 1
        && !args.iter().any(|a| {
            a.contains(['%', '$', '@', '#', ';', '|', '&', '\x60'])
                || guarded(&a.to_ascii_lowercase())
        })
}
pub fn whatif_preview_is_real(command: &str) -> bool {
    let Ok(parts) = segments(command) else {
        return false;
    };
    let mut found = false;
    for s in parts {
        let name = s.program();
        if guarded(&name) {
            if !preview(&s) {
                return false;
            }
            found = true;
        } else if remove(&name)
            || matches!(
                name.as_str(),
                "format-volume"
                    | "format"
                    | "format.com"
                    | "dd"
                    | "kill"
                    | "shutdown"
                    | "reboot"
                    | "halt"
                    | "poweroff"
                    | "init"
                    | "telinit"
                    | "systemctl"
            )
            || name.starts_with("mkfs")
        {
            return false;
        }
    }
    found
}
fn drive(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}
fn drive_root(path: &str) -> bool {
    let path = path.trim_matches(['\'', '"']).replace('\\', "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    if !drive(path) {
        return false;
    }
    let mut depth = 0usize;
    for part in path[2..].split('/') {
        match part {
            "" | "." => {}
            ".." => depth = depth.saturating_sub(1),
            "*" | "*.*" if depth == 0 => return true,
            _ => depth += 1,
        }
    }
    depth == 0
}
pub fn requires_review(command: &str) -> bool {
    let Ok(parts) = segments(command) else {
        return true;
    };
    let real_preview = whatif_preview_is_real(command);
    for s in parts {
        let name = s.program();
        if guarded(&name) && (!real_preview || !preview(&s)) {
            return true;
        }
        if name == "format-volume" {
            return true;
        }
        if matches!(name.as_str(), "format" | "format.com")
            && s.args().iter().any(|a| drive(a) || a.contains('%'))
        {
            return true;
        }
        if remove(&name) {
            let recursive = s.args().iter().any(|a| {
                let lower = a.to_ascii_lowercase();
                lower == "/s"
                    || (lower.len() >= 2 && "-recurse".starts_with(&lower))
                    || (lower.starts_with('-') && !lower.starts_with("--") && lower.contains('r'))
            });
            let root = s.args().iter().flat_map(|a| a.split(',')).any(|word| {
                let low = word.to_ascii_lowercase();
                let path = low
                    .strip_prefix("-path:")
                    .or_else(|| low.strip_prefix("-literalpath:"))
                    .unwrap_or(&low);
                drive_root(path) || path.contains(['%', '$']) || path.starts_with("\\\\")
            });
            if root && (recursive || name == "rm") {
                return true;
            }
        }
    }
    false
}
