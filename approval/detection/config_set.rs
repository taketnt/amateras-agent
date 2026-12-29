//! Changes to approval-policy keys require confirmation.
use super::deny_projection::{basename, deny_projection_variants, Checked, UNKNOWN};
const VALUE_FLAGS: &[&str] = &[
    "--profile",
    "-p",
    "--config",
    "--model",
    "-m",
    "--provider",
    "--reasoning",
    "--toolsets",
    "-t",
    "--resume",
    "-r",
    "--skills",
    "-s",
    "--oneshot",
    "-z",
    "--usage-file",
    "--in",
    "--cpu-profile",
];
pub fn policy_key(key: &str) -> bool {
    let key = key
        .trim_matches(['\'', '"'])
        .split('=')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        key.split('.').next(),
        Some("approvals" | "command_allowlist")
    )
}
pub fn config_set_approval_policy(command: &str) -> Checked<bool> {
    for line in deny_projection_variants(command)? {
        let lexed = super::deny_projection::scan(&line)?;
        let words: Vec<_> = lexed.iter().flatten().map(|w| w.text.as_str()).collect();
        let Some(tool) = words.first() else { continue };
        let mut i = 1usize;
        match basename(tool) {
            "amateras" | "ai.amateras" => {}
            py if py.starts_with("python") => {
                let Some(pos) = words
                    .iter()
                    .position(|w| matches!(*w, "amateras_cli.main" | "-mamateras_cli.main"))
                else {
                    continue;
                };
                i = pos + 1;
            }
            _ => continue,
        }
        let mut stage = 0;
        while let Some(&word) = words.get(i) {
            if word.starts_with('-') {
                i += if (stage == 0 && VALUE_FLAGS.contains(&word))
                    || matches!(word, "-p" | "--profile")
                {
                    2
                } else {
                    1
                };
                if i > words.len() {
                    return Err(UNKNOWN);
                }
                continue;
            }
            match stage {
                0 if word == "config" => stage = 1,
                1 if matches!(word, "set" | "unset") => stage = 2,
                2 if policy_key(word) => return Ok(true),
                _ if stage == 0 && words[i + 1..].contains(&"config") => return Err(UNKNOWN),
                _ => break,
            }
            i += 1;
        }
        if stage == 2 && i >= words.len() {
            return Err(UNKNOWN);
        }
    }
    Ok(false)
}

pub fn requires_review(command: &str) -> bool {
    config_set_approval_policy(command).unwrap_or(true)
}
