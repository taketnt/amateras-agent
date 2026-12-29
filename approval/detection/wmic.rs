//! Flag shadow copy deletion, including quoted interpreter payloads.
use super::wrappers::{base, segments, Incomplete};
fn scan(command: &str, depth: u8) -> Result<bool, Incomplete> {
    if depth > 3 || command.len() > 65536 {
        return Err(Incomplete);
    }
    for segment in segments(command)? {
        let name = segment.program();
        let args = segment.args();
        if name == "wmic" {
            let mut shadow = false;
            for word in args {
                let word = word.to_ascii_lowercase();
                for token in word.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                    if token == "shadowcopy" {
                        shadow = true
                    } else if shadow && token == "delete" {
                        return Ok(true);
                    }
                }
                if word.contains(['%', '$', '^']) {
                    return Err(Incomplete);
                }
            }
        } else if matches!(
            name.as_str(),
            "ssh" | "wsl" | "xargs" | "doas" | "cmd" | "powershell" | "pwsh" | "start" | "call"
        ) {
            for (i, arg) in args.iter().enumerate() {
                if base(arg) == "wmic" {
                    if scan(&args[i..].join(" "), depth + 1)? {
                        return Ok(true);
                    }
                    break;
                }
                if arg.to_ascii_lowercase().contains("wmic") && scan(arg, depth + 1)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}
pub fn requires_review(command: &str) -> bool {
    scan(command, 0).unwrap_or(true)
}
