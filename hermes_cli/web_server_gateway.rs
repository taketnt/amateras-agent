use serde_json::Value;
pub fn strip_session_list_rows(rows: &mut [Value]) {
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        row.remove("system_prompt");
        row.remove("model_config");
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("API_SERVER_KEY", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        gateway,
        platforms,
    }
}

pub fn matches_root_requiring_gateway_verbs(value: &str) -> bool {
    matches!(value, "restart" | "start" | "stop")
}

pub fn matches_platform_dead_states(value: &str) -> bool {
    matches!(value, "fatal" | "disconnected" | "stopped")
}

crate::native::patterns::compiled!(ANSI_ESCAPE_PATTERN, r#"\x1b\[[0-9;?]*[A-Za-z]"#);
