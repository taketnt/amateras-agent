pub fn format_url_host(host: &str) -> String {
    let host = host.trim_matches(crate::utils::text::whitespace);
    let inner = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if inner.contains(':') {
        format!("[{}]", inner.replace('%', "%25"))
    } else {
        host.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_ipv6_and_escapes_scope_once_per_call() {
        for input in ["  fe80::1%en0  ", "[fe80::1%en0]"] {
            assert_eq!(format_url_host(input), "[fe80::1%25en0]");
        }
        assert_eq!(format_url_host(" [::1] "), "[::1]");
        assert_eq!(format_url_host(" localhost "), "localhost");
        assert_eq!(format_url_host("[name]"), "[name]");
        // Python's strip also removes the information separators.
        assert_eq!(format_url_host("\x1c::1\x1f"), "[::1]");
        assert_eq!(format_url_host("[a:b"), "[[a:b]");
    }
}
