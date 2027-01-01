//! Inspect command words only. No password prompts, storage or injection.
use crate::approval::detection::wrappers::{base, segments, Incomplete};
pub fn sudo_invocations(command: &str) -> Result<Vec<Vec<String>>, Incomplete> {
    let mut matches = Vec::new();
    for part in segments(command)? {
        for i in part.chain {
            if matches!(base(&part.words[i]).as_str(), "sudo" | "sudoedit") {
                matches.push(part.words[i..].to_vec());
            }
        }
    }
    Ok(matches)
}
pub fn count_real_sudo_invocations(command: &str) -> Result<usize, Incomplete> {
    Ok(sudo_invocations(command)?.len())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("SUDO_PASSWORD", InputType::Text, None)]
};

pub const ORDERED_SUDO_HEADLESS_FAILURES: &[&str] = &[
    "sudo: a password is required",
    "sudo: no tty present",
    "sudo: a terminal is required",
];

crate::native::inputs::required! {
    Result {
        done,
    }
}

crate::native::inputs::assign! {
    Result {
        set_done ["done"] => true,
    }
}
