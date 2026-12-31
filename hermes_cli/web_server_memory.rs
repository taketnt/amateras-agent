use serde_json::Value;
pub fn string_list(value: &Value) -> Vec<String> {
    if !value.is_array() {
        return Vec::new();
    }
    super::web_server_cron::string_list(value, true).unwrap_or_default()
}
pub fn provider_schema(fields: &Value) -> Vec<&Value> {
    fields
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item.is_object())
        .collect()
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        plugins,
    }
    MemoryCfg {
        provider_config,
    }
}
