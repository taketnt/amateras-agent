//! Recognized program names for gateway status checks. This is not a launcher.
use std::collections::BTreeSet;
pub fn resolve_cli_launcher_names(
    configured: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for raw in std::iter::once("amateras".to_owned()).chain(configured) {
        let lower = raw.trim().to_ascii_lowercase();
        let base = lower.strip_suffix(".exe").unwrap_or(&lower);
        if !base
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            || !base
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            continue;
        }
        names.insert(base.to_owned());
        names.insert(format!("{base}.exe"));
    }
    names
}
pub fn launcher_matches(argv: &[String], launchers: &BTreeSet<String>) -> bool {
    argv.first()
        .and_then(|s| s.rsplit(['/', '\\']).next())
        .is_some_and(|name| launchers.contains(&name.to_ascii_lowercase()))
}
