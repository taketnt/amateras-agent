//! Dispatch guards for an explicitly ignored user configuration.
use serde_json::Value;

pub const CONFIG_IGNORED: &str = "config.yaml is ignored in this run (--ignore-user-config, --safe-mode): start Amateras without it to change settings";

pub fn runs_ignoring_config(args: &Value) -> bool {
    match args["command"].as_str() {
        Some(
            "chat" | "status" | "dump" | "insights" | "usage" | "logs" | "prompt-size"
            | "completion",
        ) => true,
        Some("acp") => args["setup"] == false && args["setup_browser"] == false,
        Some("doctor") => args["fix"] == false && args["ack"].is_null(),
        Some("config") => {
            args["config_command"].is_null()
                || matches!(
                    args["config_command"].as_str(),
                    Some("show" | "get" | "path" | "env-path" | "check")
                )
        }
        Some("gateway") => matches!(args["gateway_command"].as_str(), Some("run" | "status")),
        Some("sessions") => {
            args["sessions_action"].is_null()
                || matches!(
                    args["sessions_action"].as_str(),
                    Some("list" | "browse" | "export" | "stats" | "pinned")
                )
        }
        _ => false,
    }
}

pub fn run_command<T>(
    args: &Value,
    user_config_ignored: bool,
    command: impl FnOnce(&Value) -> Result<T, (i32, String)>,
) -> Result<T, (i32, String)> {
    if user_config_ignored && !runs_ignoring_config(args) {
        return Err((1, format!("Error: {CONFIG_IGNORED}")));
    }
    command(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_explicit_flags() {
        assert!(runs_ignoring_config(&json!({"command":"config"})));
        assert!(runs_ignoring_config(
            &json!({"command":"doctor","fix":false})
        ));
        assert!(!runs_ignoring_config(&json!({"command":"doctor"})));
        assert!(!runs_ignoring_config(
            &json!({"command":"acp","setup":false})
        ));
        assert!(!runs_ignoring_config(&json!({"command":"gateway"})));
        let args = json!({"command":"sessions","sessions_action":"delete"});
        let error = run_command::<()>(&args, true, |_| panic!()).unwrap_err();
        assert_eq!(error.0, 1);
        assert_eq!(run_command(&args, false, |_| Ok(1)), Ok(1));
    }
}
