//! Static stdin-password checks. Never load credentials during detection.
use super::{
    pipe_launchers::{assignment, option_takes_next},
    wrappers::{base, segments, Incomplete},
};
pub const SUDO_STDIN_DESCRIPTION: &str = "sudo password input through stdin";
pub fn sudo_requests_stdin(args: &[String]) -> Result<bool, Incomplete> {
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        if matches!(flag.as_str(), "<" | ">" | ">>") {
            i += 2;
            continue;
        }
        if assignment(flag) {
            i += 1;
            continue;
        }
        if flag == "-" || flag == "--" || !flag.starts_with('-') {
            break;
        }
        if let Some(long) = flag.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or("");
            if name.len() >= 2 && "stdin".starts_with(name) {
                return Ok(true);
            }
        } else {
            for ch in flag.chars().skip(1) {
                if ch == 'S' {
                    return Ok(true);
                }
                if "ugUCDhpRrtTac".contains(ch) {
                    break;
                }
            }
        }
        i += if option_takes_next("sudo", flag)? {
            2
        } else {
            1
        };
        if i > args.len() {
            return Err(Incomplete);
        }
    }
    Ok(false)
}
pub fn check_sudo_stdin_guard(command: &str) -> Result<bool, Incomplete> {
    for s in segments(command)? {
        for (i, w) in s.words.iter().enumerate() {
            if i != 0 && !s.chain.contains(&i) {
                continue;
            }
            if matches!(base(w).as_str(), "sudo" | "sudoedit")
                && sudo_requests_stdin(&s.words[i + 1..])?
            {
                return Ok(true);
            }
        }
        if matches!(
            s.program().as_str(),
            "ssh" | "su" | "runuser" | "watch" | "parallel" | "xargs"
        ) && s
            .args()
            .iter()
            .any(|v| v.to_ascii_lowercase().contains("sudo"))
        {
            return Err(Incomplete);
        }
    }
    Ok(false)
}
pub fn requires_review(command: &str) -> bool {
    check_sudo_stdin_guard(command).unwrap_or(true)
}
