pub fn skill_refusal(locked: bool) -> Result<(), &'static str> {
    if locked {
        Err("skill is locked")
    } else {
        Ok(())
    }
}
pub fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|s| {
            let base = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
            let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || base
                    .strip_prefix("COM")
                    .or_else(|| base.strip_prefix("LPT"))
                    .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
            !device
                && !s.is_empty()
                && s.trim() == s
                && !s.starts_with('.')
                && !s.ends_with('.')
                && s.len() <= 255
        })
}

pub fn matches_wrappers(value: &str) -> bool {
    matches!(
        value,
        "sudo"
            | "env"
            | "command"
            | "builtin"
            | "exec"
            | "nohup"
            | "setsid"
            | "time"
            | "nice"
            | "xargs"
    )
}

pub fn matches_recursive(value: &str) -> bool {
    matches!(
        value,
        "rm" | "mv" | "chmod" | "chown" | "chgrp" | "chattr" | "setfacl" | "rsync" | "find"
    )
}

pub fn matches_git_mutations(value: &str) -> bool {
    matches!(
        value,
        "add"
            | "am"
            | "apply"
            | "checkout"
            | "clean"
            | "commit"
            | "merge"
            | "mv"
            | "pull"
            | "rebase"
            | "reset"
            | "restore"
            | "revert"
            | "rm"
            | "stash"
            | "switch"
            | "cherry-pick"
    )
}

pub fn matches_writes_last_operand(value: &str) -> bool {
    matches!(value, "cp" | "install" | "ln" | "rsync" | "scp")
}

pub fn matches_writes_every_operand(value: &str) -> bool {
    matches!(
        value,
        "rm" | "rmdir"
            | "unlink"
            | "truncate"
            | "shred"
            | "touch"
            | "chmod"
            | "chown"
            | "chgrp"
            | "chattr"
            | "setfacl"
            | "mkdir"
            | "mv"
            | "patch"
            | "dos2unix"
            | "unix2dos"
            | "xattr"
            | "ed"
            | "ex"
            | "vi"
            | "vim"
            | "nvim"
            | "nano"
            | "emacs"
    )
}

pub fn matches_inplace_editors(value: &str) -> bool {
    matches!(value, "sed" | "perl" | "ruby")
}

crate::native::inputs::required! {
    Found {
        path,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        curator ["curator"],
    }
}
