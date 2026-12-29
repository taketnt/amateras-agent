//! Project the active profile theme for runtime.describe.
use serde_json::{json, Value};
use std::path::Path;
pub fn resolved_skin<E>(home: &Path, load: impl FnOnce(&Path) -> Result<Value, E>) -> Value {
    let Ok(skin) = load(&home.join("config.yaml")) else {
        return json!({});
    };
    if !skin.is_object() || !skin["name"].is_string() {
        return json!({});
    }
    json!({"name":skin["name"],"colors":skin["colors"],"light_colors":skin["light_colors"],
"dark_colors":skin["dark_colors"],"branding":skin["branding"],"banner_logo":skin["banner_logo"],
"banner_hero":skin["banner_hero"],"tool_prefix":skin["tool_prefix"],
"help_header":skin["branding"]["help_header"].as_str().unwrap_or_default(),"customCSS":skin["custom_css"]})
}
