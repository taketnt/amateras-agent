pub fn dashboard_subcommand_index(argv: &[String]) -> Option<usize> {
    argv.iter()
        .position(|s| matches!(s.as_str(), "serve" | "dashboard"))
}
pub fn is_ephemeral_port_zero_backend(argv: &[String]) -> bool {
    dashboard_subcommand_index(argv).is_some()
        && (argv
            .windows(2)
            .any(|args| args[0] == "--port" && args[1] == "0")
            || argv.iter().any(|arg| {
                arg.strip_prefix("--port=")
                    .is_some_and(|v| v.trim_matches(crate::utils::text::whitespace) == "0")
            }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn port_zero_backends() {
        assert_eq!(
            dashboard_subcommand_index(&argv(&["hermes", "serve"])),
            Some(1)
        );
        assert!(is_ephemeral_port_zero_backend(&argv(&[
            "x",
            "dashboard",
            "--port",
            "0"
        ])));
        assert!(is_ephemeral_port_zero_backend(&argv(&[
            "x",
            "serve",
            "--port=\x1c0 "
        ])));
        assert!(!is_ephemeral_port_zero_backend(&argv(&[
            "x", "serve", "--port", "8080"
        ])));
        assert!(!is_ephemeral_port_zero_backend(&argv(&[
            "x", "run", "--port", "0"
        ])));
        assert!(!is_ephemeral_port_zero_backend(&argv(&[
            "x", "serve", "--port"
        ])));
    }
}
