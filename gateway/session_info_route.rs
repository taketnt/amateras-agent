//! Select display-only channel routing metadata from locally resolved profiles.
use serde_json::{json, Value};
#[derive(Default, Clone, Debug, PartialEq)]
pub struct ChannelRoute {
    pub model: Option<String>,
    pub route: Option<Value>,
    pub unresolved_provider: Option<String>,
}
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
pub fn channel_override_route(config: &Value, source: &Value, providers: &Value) -> ChannelRoute {
    let Some(platform) = source["platform"].as_str() else {
        return ChannelRoute::default();
    };
    let overrides = &config["platforms"][platform]["channel_overrides"];
    let Some(channel) = ["chat_id", "thread_id", "parent_chat_id"]
        .iter()
        .filter_map(|key| text(&source[*key]))
        .find_map(|id| overrides.get(id.as_str()).filter(|v| v.is_object()))
    else {
        return ChannelRoute::default();
    };
    let mut selected = ChannelRoute {
        model: text(&channel["model"]),
        ..ChannelRoute::default()
    };
    let Some(provider) = text(&channel["provider"]) else {
        return selected;
    };
    let Some(runtime) = providers
        .get(provider.as_str())
        .filter(|v| v.is_object() && v["resolved"] != false)
    else {
        selected.unresolved_provider = Some(provider);
        return selected;
    };
    let identity = text(&runtime["session_provider"])
        .or_else(|| text(&runtime["provider"]))
        .unwrap_or(provider);
    let url = runtime["base_url"]
        .as_str()
        .filter(|s| !s.contains(['@', '?', '#']) && !s.chars().any(char::is_control))
        .unwrap_or_default();
    selected.route = Some(json!({"provider":identity,"base_url":url,"_runtime_resolved":true}));
    if selected.model.is_none() {
        selected.model = text(&runtime["model"])
    }
    selected
}
