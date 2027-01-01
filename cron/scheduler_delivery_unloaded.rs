//! Detect configured home channels whose selected platform is not loaded.
use serde_json::Value;
pub(super) fn selected(name: &str) -> bool {
    matches!(
        name,
        "slack" | "a2a" | "msteams" | "teams" | "google_chat" | "googlechat" | "line"
    )
}
pub fn saved_home_channel<'a>(blocks: &'a Value, name: &str) -> Option<&'a Value> {
    let home = &blocks[name]["home_channel"];
    match &home["chat_id"] {
        Value::String(s) if !s.is_empty() => Some(home),
        Value::Number(n) if n.as_i64() != Some(0) => Some(home),
        _ => None,
    }
}
pub fn unloaded_home_platforms(blocks: &Value, loaded: impl Fn(&str) -> bool) -> Vec<String> {
    let mut names: Vec<_> = blocks
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .filter(|n| selected(n) && saved_home_channel(blocks, n).is_some() && !loaded(n))
        .cloned()
        .collect();
    names.sort();
    names
}
pub fn moved_platform_hint(name: &str, loaded: bool, hint: impl FnOnce(&str) -> String) -> String {
    let key = name.trim().to_ascii_lowercase();
    if loaded || !selected(&key) {
        String::new()
    } else {
        hint(&key)
    }
}
pub fn unloaded_home_error(name: &str, hint: &str) -> String {
    let remedy = if hint.is_empty() {
        format!(". Install or enable the plugin that provides '{name}' (`amateras plugins list`)")
    } else {
        hint.to_owned()
    };
    format!("{name} home channel skipped: no loaded plugin provides the platform{remedy}, or remove platforms.{name}.home_channel from config.yaml")
}
pub fn note_unloaded_homes(
    names: &[String],
    skipped: &mut Vec<String>,
    hint: impl Fn(&str) -> String,
) {
    for name in names {
        let msg = unloaded_home_error(name, &hint(name));
        if !skipped.contains(&msg) {
            skipped.push(msg)
        }
    }
}
pub type PlatformRef = (String, Option<String>);
pub trait Registration {
    fn parse(&self, platform: &str, target: &str) -> Result<Option<PlatformRef>, String>;
    fn validate(
        &self,
        platform: &str,
        target: &str,
        fallback: PlatformRef,
    ) -> Result<PlatformRef, String>;
}
pub fn moved_platform_ref(
    registry: &dyn Registration,
    platform: &str,
    target: &str,
) -> Result<PlatformRef, String> {
    if !selected(platform) {
        return Err("unsupported platform".into());
    }
    if let Some(parsed) = registry.parse(platform, target)? {
        return Ok(parsed);
    }
    let (chat, thread) = target.split_once(':').unwrap_or((target, ""));
    registry.validate(
        platform,
        target,
        (chat.into(), (!thread.is_empty()).then(|| thread.into())),
    )
}
crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        home_channel,
    }
}

crate::native::inputs::required! {
    Block {
        home_channel,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Home {
        chat_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_saved_missing_homes() {
        let names = unloaded_home_platforms(
            &json!({"slack":{"home_channel":{"chat_id":"x"}},"line":{"home_channel":{"chat_id":"y"}},"relay":{"home_channel":{"chat_id":"r"}}}),
            |n| n == "line",
        );
        assert_eq!(names, ["slack"]);
        let mut skips = vec![];
        for _ in 0..2 {
            note_unloaded_homes(&names, &mut skips, |_| String::new())
        }
        assert_eq!(skips.len(), 1);
    }
}
