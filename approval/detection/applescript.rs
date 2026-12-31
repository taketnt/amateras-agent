//! Classify inline AppleScript and opaque script sources.
use super::wrappers::{segments, Incomplete};
use std::collections::BTreeSet;
pub const OSASCRIPT_OPAQUE_DESCRIPTION: &str = "The AppleScript source is not fully visible";
pub const OSASCRIPT_RISKY_DESCRIPTION: &str =
    "AppleScript can change data, control applications or execute code";
fn risky(text: &str) -> bool {
    let lower = text.to_lowercase();
    if lower.contains(['«', '»']) {
        return true;
    }
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    for (i, w) in words.iter().enumerate() {
        if matches!(
            *w,
            "close"
                | "quit"
                | "delete"
                | "erase"
                | "trash"
                | "move"
                | "write"
                | "save"
                | "revert"
                | "empty"
                | "keystroke"
                | "click"
                | "restart"
                | "eject"
                | "kill"
                | "shutdown"
                | "logout"
                | "keycode"
                | "execute"
                | "replacing"
        ) {
            return true;
        }
        if *w == "set"
            && words[i + 1..].iter().take(4).any(|s| {
                matches!(
                    *s,
                    "contents"
                        | "text"
                        | "value"
                        | "data"
                        | "paragraph"
                        | "paragraphs"
                        | "word"
                        | "words"
                        | "character"
                        | "characters"
                        | "attribute"
                        | "eof"
                )
            })
        {
            return true;
        }
    }
    let joined = words.join(" ");
    [
        "shut down",
        "log out",
        "key code",
        "perform action",
        "do script",
        "do shell script",
        "run script",
        "load script",
        "store script",
        "do javascript",
        "open for access",
        "saving no",
        "without saving",
    ]
    .iter()
    .any(|phrase| joined.contains(*phrase))
}
pub fn classify_osascript(text: &str) -> Result<BTreeSet<&'static str>, Incomplete> {
    let mut out = BTreeSet::new();
    for s in segments(text)? {
        let name = s.program();
        let args = s.args();
        if !matches!(name.as_str(), "osascript" | "osacompile") {
            if matches!(
                name.as_str(),
                "ssh"
                    | "parallel"
                    | "watch"
                    | "launchctl"
                    | "caffeinate"
                    | "arch"
                    | "sandbox-exec"
                    | "unbuffer"
                    | "perl"
                    | "ruby"
                    | "php"
                    | "node"
                    | "nodejs"
                    | "automator"
                    | "python"
                    | "python3"
            ) && args.iter().any(|a| {
                let v = a.to_ascii_lowercase();
                v.contains("osascript") || v.contains("osacompile")
            }) {
                out.insert(OSASCRIPT_OPAQUE_DESCRIPTION);
            }
            continue;
        }
        let mut pieces = vec![];
        let mut opaque = s.piped;
        let mut i = 0;
        while let Some(flag) = args.get(i) {
            match flag.as_str() {
                "-e" => {
                    i += 1;
                    pieces.push(args.get(i).ok_or(Incomplete)?.as_str());
                }
                "-l" => {
                    i += 1;
                    if !args
                        .get(i)
                        .ok_or(Incomplete)?
                        .eq_ignore_ascii_case("AppleScript")
                    {
                        out.insert(OSASCRIPT_RISKY_DESCRIPTION);
                    }
                }
                ">" | ">>" => {
                    i += 1;
                    if i >= args.len() {
                        return Err(Incomplete);
                    }
                }
                "-s" if name == "osascript" => {
                    i += 1;
                    if i >= args.len() {
                        return Err(Incomplete);
                    }
                }
                "-o" | "-r" | "-t" | "-c" if name == "osacompile" => {
                    i += 1;
                    if i >= args.len() {
                        return Err(Incomplete);
                    }
                }
                "-" | "--" | "<" => {
                    opaque = true;
                    break;
                }
                _ if flag.starts_with("-e") => pieces.push(&flag[2..]),
                _ => {
                    if pieces.is_empty() || flag.starts_with('-') {
                        opaque = true
                    }
                    break;
                }
            }
            i += 1;
        }
        if opaque || pieces.is_empty() {
            out.insert(OSASCRIPT_OPAQUE_DESCRIPTION);
        }
        let program = pieces.join("\n");
        if risky(&program) || risky(&program.replace("¬\n", "").replace("¬\r\n", "")) {
            out.insert(OSASCRIPT_RISKY_DESCRIPTION);
        }
    }
    Ok(out)
}
pub fn requires_review(command: &str) -> bool {
    classify_osascript(command)
        .map(|v| !v.is_empty())
        .unwrap_or(true)
}

pub fn matches_carriers(value: &str) -> bool {
    matches!(
        value,
        "sh" | "bash"
            | "zsh"
            | "ksh"
            | "dash"
            | "fish"
            | "csh"
            | "tcsh"
            | "ash"
            | "eval"
            | "source"
            | "."
            | "xargs"
            | "parallel"
            | "ssh"
            | "doas"
            | "su"
            | "watch"
            | "script"
            | "launchctl"
            | "caffeinate"
            | "arch"
            | "sandbox-exec"
            | "unbuffer"
            | "perl"
            | "ruby"
            | "php"
            | "node"
            | "nodejs"
            | "automator"
    )
}
