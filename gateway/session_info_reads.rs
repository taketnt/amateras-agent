//! Format owner-scoped, previously authorized inventories without reading secrets.
use serde_json::{json, Value};
pub fn owner_lines(lines: &[String]) -> Value {
    json!({"type":"exec","output":lines.join("\n").trim_matches('\n')})
}
pub fn run_info_read(
    name: &str,
    toolsets: &Value,
    enabled: &[String],
    platforms: &Value,
) -> Result<Value, &'static str> {
    let mut lines = Vec::new();
    match name {
        "toolsets" => {
            lines.push("Toolsets".into());
            let mut inventory: Vec<_> = toolsets.as_object().into_iter().flatten().collect();
            inventory.sort_by(|a, b| a.0.cmp(b.0));
            for (name, info) in inventory {
                if !info.is_object() {
                    continue;
                }
                let marker = if enabled.contains(name) { "(*)" } else { "   " };
                let count = info["tool_count"].as_u64().unwrap_or_default();
                let desc = info["description"].as_str().unwrap_or_default();
                lines.push(format!("  {marker} {name:<18} [{count:>2} tools] - {desc}"))
            }
            lines.push("  (*) Currently enabled".into());
        }
        "platforms" => {
            lines.push("Gateway platforms".into());
            for (key, label) in [
                ("slack", "Slack"),
                ("a2a", "A2A"),
                ("teams", "Microsoft Teams"),
                ("google_chat", "Google Chat"),
                ("line", "LINE"),
            ] {
                let enabled = platforms[key]["enabled"] == true || platforms[key] == true;
                lines.push(format!(
                    "  {label:<18} {}",
                    if enabled { "enabled" } else { "disabled" }
                ))
            }
        }
        _ => return Err("unknown_info_read"),
    }
    Ok(owner_lines(&lines))
}
