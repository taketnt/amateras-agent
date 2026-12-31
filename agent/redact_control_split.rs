use super::redaction::as_read::invisible;
pub fn strip_shadow(text: &str) -> String {
    let plain = crate::utils::text::strip_ansi(text);
    plain
        .chars()
        .filter(|&ch| !invisible(ch) && ch != '\r')
        .collect()
}
/// A split secret is replaced as a unit, preserving unrelated lines.
pub fn protect(text: &str, mask: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let shadow = strip_shadow(line);
        if shadow != line && mask(&shadow) != shadow {
            out.push_str("***");
            if line.ends_with('\n') {
                out.push('\n')
            }
        } else {
            out.push_str(&mask(line))
        }
    }
    out
}
