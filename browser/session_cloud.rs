//! Browser selection reads only the supplied profile configuration.
use serde_json::Value;
pub const DEFAULT_COMMAND_TIMEOUT: u64 = 30;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Auto,
    Lightpanda,
}
pub fn browser_section(config: &Value) -> &Value {
    &config["browser"]
}
fn timeout(v: &Value, fallback: u64, min: u64) -> u64 {
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .map(|n| (n.max(0) as u64).max(min))
        .unwrap_or(fallback)
}
pub fn command_timeout(config: &Value) -> u64 {
    timeout(
        &config["browser"]["command_timeout"],
        DEFAULT_COMMAND_TIMEOUT,
        5,
    )
}
pub fn inactivity_timeout(config: &Value, default: u64) -> u64 {
    timeout(&config["browser"]["inactivity_timeout"], default, 30)
}
pub fn get_browser_engine(config: &Value) -> Engine {
    if config["browser"]["engine"]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("lightpanda"))
    {
        Engine::Lightpanda
    } else {
        Engine::Auto
    }
}
pub fn is_headed_mode(config: &Value) -> bool {
    config["browser"]["headed"] == true
}
pub fn auto_local_for_private_urls(config: &Value) -> bool {
    config["browser"]["auto_local_for_private_urls"] != false
}
pub fn allow_private_urls(config: &Value) -> bool {
    config["browser"]["allow_private_urls"] == true
}
pub fn chromium_args(config: &Value) -> Vec<&str> {
    let raw = &config["browser"]["chromium_args"];
    let args: Vec<_> = match raw {
        Value::String(s) => s.split([',', '\n']).collect(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    args.into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
/// No automatic cloud fallback. An explicit provider must be registered in this profile.
pub fn browser_backend_name<'a>(
    choice: Option<&'a str>,
    registered: &[String],
    private_url: bool,
    config: &Value,
) -> Result<&'a str, &'static str> {
    if private_url {
        if !allow_private_urls(config) {
            return Err("private navigation disabled");
        }
        if !auto_local_for_private_urls(config) {
            return Err("private navigation requires local backend");
        }
        return Ok("local");
    }
    match choice.map(str::trim) {
        None | Some("" | "local" | "auto") => Ok("local"),
        Some(name) if registered.iter().any(|v| v == name) => Ok(name),
        _ => Err("browser provider unavailable"),
    }
}

pub fn matches_unregistered_choices(value: &str) -> bool {
    matches!(value, "local" | "camofox")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        cloud_provider,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Section {
        cloud_provider ["cloud_provider"],
    }
}
