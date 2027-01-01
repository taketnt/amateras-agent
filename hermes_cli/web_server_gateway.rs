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

pub const DASHBOARD_JSON_RESPONSE_BODY_MAX_BYTES: usize = 1024 * 1024;
pub const TOPOLOGY_CACHE_TTL: f64 = 10.0;
pub const WINDOWS_11_MIN_BUILD: usize = 22000;
pub const RESTART_REASON_MAX: usize = 300;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        multiplex_standalone_reason,
    }
    Value {
        writer_pid,
        writer_start_time,
    }
}

crate::native::inputs::required! {
    Runtime {
        multiplex_standalone_reason,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    State {
        listener_base ["listener_base"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        extra,
    }
    Cfg {
        gateway,
        platforms,
    }
    State {
        listener_base,
        state,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_served_profiles ["served_profiles"],
    }
}
