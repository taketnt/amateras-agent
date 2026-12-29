//! Display only public tool descriptions and the five supported messaging adapters.
use crate::gateway::config::GatewayConfig;
use crate::tools::{registry::Names, toolsets::Toolsets};
use std::path::Path;

pub fn platforms_verb_notice(arg: &str, translate: impl FnOnce(&str) -> String) -> Option<String> {
    let action = arg.split_whitespace().next()?.to_ascii_lowercase();
    matches!(action.as_str(), "pause" | "resume").then(|| translate(&action))
}

fn header(title: &str, width: usize) -> Vec<String> {
    let bar = format!("+{}+", "-".repeat(width));
    let pad = width.saturating_sub(title.chars().count());
    let middle = format!(
        "|{}{title}{}|",
        " ".repeat(pad / 2),
        " ".repeat(pad - pad / 2)
    );
    vec![String::new(), bar.clone(), middle, bar, String::new()]
}

pub fn toolsets_lines(
    catalog: &Toolsets,
    enabled: &Names,
    t: impl Fn(&str) -> String,
) -> Vec<String> {
    let mut out = header(&t("cli.toolsets.header"), 58);
    for name in catalog.get_toolset_names() {
        if let Some(group) = catalog.get_toolset(&name) {
            let marker = if enabled.contains(&name) {
                "(*)"
            } else {
                "   "
            };
            let count = catalog.resolve_toolset(&name).len();
            out.push(format!(
                "  {marker} {name:<18} [{count:>2} tools] - {}",
                group.description
            ));
        }
    }
    for key in ["currently_enabled_legend", "tip_enable_all", "example"] {
        if key != "example" {
            out.push(String::new());
        }
        out.push(format!("  {}", t(&format!("cli.toolsets.{key}"))));
    }
    out.push(String::new());
    out
}

pub fn platforms_lines(
    config: Option<&GatewayConfig>,
    home: &Path,
    t: impl Fn(&str) -> String,
) -> Vec<String> {
    let label = |key: &str| t(&format!("cli.gateway_status.{key}"));
    let mut out = header(&label("header"), 60);
    if let Some(config) = config {
        out.push(format!("  {}", label("platform_config_header")));
        out.push(format!("  {}", "-".repeat(55)));
        for (id, name) in [
            ("slack", "Slack"),
            ("a2a", "A2A"),
            ("teams", "Teams"),
            ("google_chat", "Google Chat"),
            ("line", "LINE"),
        ] {
            if let Some(item) = config.platforms.get(id).filter(|p| p.settings.enabled) {
                let channel = item
                    .settings
                    .home_channel
                    .as_ref()
                    .map(|c| format!(" → {}", c.name))
                    .unwrap_or_default();
                out.push(format!("    ✓ {name:<12} {}{channel}", label("enabled")));
            } else {
                out.push(format!("    ○ {name:<12} {}", label("not_configured")));
            }
        }
        out.push(format!("\n  {}", label("conversations_persist")));
        out.push(format!("\n  {}", label("to_start")));
        out.push("    amateras gateway PORT".into());
    } else {
        out.push(format!("  {}", label("load_error")));
        out.push(format!("  {}", label("to_configure")));
    }
    out.push(format!(
        "  {} {}",
        label("config_file"),
        home.join("config.yaml").display()
    ));
    out.push(String::new());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_word_controls_the_notice() {
        assert_eq!(
            platforms_verb_notice(" PaUSE slack", str::to_owned).as_deref(),
            Some("pause")
        );
        assert!(platforms_verb_notice("list resume", |_| panic!()).is_none());
    }
}
