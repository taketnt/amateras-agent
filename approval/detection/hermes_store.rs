//! Match protected Amateras paths, including SQLite sidecars and local credential stores.
use super::{
    deny_projection::{basename, executable, scan, Checked, UNKNOWN},
    home_fold::rewrite_resolved_amateras_home,
    output_options::output_operands,
};
pub const AMATERAS_PROTECTED_SUBPATHS: &[&str] = &[
    "state.db",
    "shared-state.db",
    "sessions",
    "browser-profile",
    "webapp",
    "mcp-tokens",
    "vault",
    "pairing",
    "platforms/pairing",
    "whatsapp/session",
    "platforms/whatsapp/session",
    "matrix/store",
    "platforms/matrix/store",
    "backend_migration",
];
pub fn protected_store_path(path: &str, root_only: bool) -> bool {
    let p = rewrite_resolved_amateras_home(path)
        .replace('\\', "/")
        .to_ascii_lowercase();
    let mut components = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            _ => components.push(part),
        }
    }
    let Some(i) = components.iter().position(|s| {
        matches!(
            *s,
            ".amateras" | "$amateras_home" | "\x24{amateras_home}" | "%amateras_home%"
        )
    }) else {
        return false;
    };
    let tail = components[i + 1..].join("/");
    if tail.is_empty() || tail.contains(['*', '?', '[']) {
        return true;
    }
    AMATERAS_PROTECTED_SUBPATHS.iter().any(|&store| {
        if tail == store {
            return true;
        }
        if store.ends_with(".db") {
            return tail
                .strip_prefix(store)
                .is_some_and(|s| matches!(s, "-wal" | "-journal" | "-shm"));
        }
        !(root_only && store == "sessions")
            && tail.strip_prefix(store).is_some_and(|r| r.starts_with('/'))
    })
}
fn inspect(command: &str, depth: usize) -> Checked<bool> {
    if depth > 8 {
        return Err(UNKNOWN);
    }
    let folded = rewrite_resolved_amateras_home(command);
    for words in scan(&folded)? {
        let Some(i) = executable(&words)? else {
            continue;
        };
        let tool = basename(&words[i].text).to_ascii_lowercase();
        let args: Vec<String> = words[i + 1..].iter().map(|w| w.text.clone()).collect();
        if let Some(s) = super::deny_projection::payload(&tool, &args)? {
            if inspect(&s, depth + 1)? {
                return Ok(true);
            }
        }
        for (path, _) in output_operands(&tool, &args)? {
            if protected_store_path(&path, false) {
                return Ok(true);
            }
        }
        let read = matches!(
            tool.as_str(),
            "cat"
                | "head"
                | "tail"
                | "stat"
                | "ls"
                | "du"
                | "wc"
                | "grep"
                | "egrep"
                | "echo"
                | "printf"
                | "pwd"
                | "realpath"
                | "basename"
                | "dirname"
                | "readlink"
        );
        if read {
            continue;
        }
        if matches!(tool.as_str(), "cp" | "install" | "rsync") {
            if args.last().is_some_and(|v| protected_store_path(v, false))
                || args.iter().any(|s| {
                    s == "-t" || s.starts_with("-t") || s.starts_with("--target-directory")
                })
            {
                return Ok(true);
            }
            continue;
        }
        if args.iter().any(|s| {
            protected_store_path(s, false)
                || s.split_once('=')
                    .is_some_and(|(_, value)| protected_store_path(value, false))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn requires_review(command: &str) -> bool {
    if command.len() > super::deny_projection::MAX_BYTES {
        return true;
    }
    inspect(command, 0).unwrap_or(true)
}
