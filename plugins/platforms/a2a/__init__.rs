use serde_json::{json, Value};
pub fn is_connected(enabled: bool, profile: &Value) -> bool {
    enabled
        || profile["A2A_PORT"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        || profile["A2A_PORT"].as_u64().is_some()
}
pub fn register() -> Value {
    json!({"name":"a2a","label":"A2A","default_port":9900,"allowed_users_env":"A2A_ALLOWED_USERS","allow_all_env":"A2A_ALLOW_ALL_USERS","cron_deliver_env_var":"A2A_HOME_CHANNEL","allow_update_command":false,
 "tools":["a2a_discover","a2a_call","a2a_list","a2a_history","a2a_orchestrate"]})
}

crate::native::inputs::fields! {
    @module option_inputs;
    Extra {
        enabled,
    }
}

crate::native::inputs::checks! {
    Extra {
        has_enabled ["enabled"] truthy,
    }
}
