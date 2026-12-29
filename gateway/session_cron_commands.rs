use super::session_info_reads::owner_lines;
use serde_json::Value;

pub fn cron_read(tokens: &[&str]) -> Option<&'static str> {
    match tokens.split_first() {
        None => Some("overview"),
        Some((name, flags))
            if name.eq_ignore_ascii_case("list")
                && flags.iter().all(|f| matches!(*f, "--all" | "-a")) =>
        {
            Some(if flags.is_empty() { "list" } else { "list-all" })
        }
        _ => None,
    }
}
pub fn run_cron(
    arg: &str,
    read: impl FnOnce(&str) -> Result<Vec<String>, String>,
) -> Result<Value, String> {
    let parts: Vec<_> = arg.split_whitespace().collect();
    let mode = cron_read(&parts).ok_or("invalid_params")?;
    Ok(owner_lines(&read(mode)?))
}
