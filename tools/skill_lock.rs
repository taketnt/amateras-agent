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
