pub fn dashboard_subcommand_index(argv: &[String]) -> Option<usize> {
    argv.iter()
        .position(|s| matches!(s.as_str(), "serve" | "dashboard"))
}
pub fn is_ephemeral_port_zero_backend(argv: &[String]) -> bool {
    dashboard_subcommand_index(argv).is_some()
        && (argv
            .windows(2)
            .any(|args| args[0] == "--port" && args[1] == "0")
            || argv
                .iter()
                .any(|arg| arg.strip_prefix("--port=").is_some_and(|v| v.trim() == "0")))
}
