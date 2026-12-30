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
    let tokens = super::session_commands::split(arg).map_err(|_| "invalid_params")?;
    let parts: Vec<_> = tokens.iter().map(String::as_str).collect();
    let mode = cron_read(&parts).ok_or("invalid_params")?;
    Ok(owner_lines(&read(mode)?))
}

#[test]
fn quoted_cron_reads_never_admit_writes() {
    assert_eq!(cron_read(&[]), Some("overview"));
    assert_eq!(cron_read(&["List"]), Some("list"));
    assert_eq!(
        run_cron("'LIST' \"--all\" -a", |mode| Ok(vec![mode.into()])).unwrap()["output"],
        "list-all"
    );
    for arg in ["list --write", "delete a", "list ''", "list -A"] {
        assert!(run_cron(arg, |_| panic!()).is_err());
    }
}
