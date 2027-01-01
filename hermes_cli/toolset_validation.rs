//! Validate saved selections using the local tool catalog and plugin registrations.
use super::toolset_scope::toolset_allowed_for_platform;
use crate::gateway::platform_registry::PlatformRegistry;
use crate::tools::{registry::Names, toolsets::Toolsets};
use serde_json::Value;

pub fn parse_platform_toolsets_value(value: &Value) -> Option<Vec<String>> {
    if let Some(items) = value.as_array() {
        return Some(
            items
                .iter()
                .map(|v| v.as_str().unwrap_or_default().to_owned())
                .collect(),
        );
    }
    let raw = value.as_str()?.trim();
    let mut rest = raw.strip_prefix('[')?.strip_suffix(']')?.trim();
    let mut names = Vec::new();
    while !rest.is_empty() {
        let mut chars = rest.chars();
        let quote = chars.next()?;
        if !matches!(quote, '\'' | '"') {
            return None;
        }
        let mut name = String::new();
        loop {
            match chars.next()? {
                c if c == quote => break,
                '\\' => match chars.next()? {
                    c @ ('\\' | '\'' | '"') => name.push(c),
                    't' => name.push('\t'),
                    'n' => name.push('\n'),
                    'r' => name.push('\r'),
                    _ => return None,
                },
                c => name.push(c),
            }
        }
        names.push(name);
        rest = chars.as_str().trim_start();
        if !rest.is_empty() {
            rest = rest.strip_prefix(',')?.trim_start();
        }
    }
    Some(names)
}

fn default_toolset(platform: &str) -> String {
    let suffix = match platform {
        "api_server" => "api-server",
        "google_chat" => "google-chat",
        "msteams" => "teams",
        key => key,
    };
    format!("amateras-{suffix}")
}

pub struct Resolver<'a> {
    catalog: &'a Toolsets,
    platforms: &'a PlatformRegistry,
    scope: Option<&'a str>,
    known: Names,
}

pub fn saved_toolset_resolver<'a>(
    config: &Value,
    catalog: &'a Toolsets,
    platforms: &'a PlatformRegistry,
    scope: Option<&'a str>,
    plugin_keys: &Names,
    portable_servers: &Names,
) -> Resolver<'a> {
    let mut known = plugin_keys.clone();
    known.insert("no_mcp".into());
    let configured = config["mcp_servers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys());
    for name in configured.chain(portable_servers.iter()) {
        known.insert(name.clone());
        known.insert(format!("mcp-{name}"));
    }
    Resolver {
        catalog,
        platforms,
        scope,
        known,
    }
}

impl Resolver<'_> {
    pub fn valid(&self, key: &str) -> bool {
        self.catalog.validate_toolset(key)
            || self.known.contains(key)
            || key
                .strip_prefix("amateras-")
                .is_some_and(|id| self.platforms.is_registered(self.scope, id))
    }

    #[allow(clippy::nonminimal_bool)]
    pub fn validate_platform_toolsets(&self, section: &Value) -> Vec<String> {
        let Some(entries) = section.as_object().filter(|m| !m.is_empty()) else {
            return Vec::new();
        };
        let mut warnings = Vec::new();
        let mut any = false;
        for (platform, raw) in entries {
            let default = default_toolset(platform);
            let fallback =
                self.valid(&default) || self.platforms.is_registered(self.scope, platform);
            let mut usable = false;
            let mut empty = false;
            if let Some(names) = parse_platform_toolsets_value(raw) {
                empty = names.is_empty();
                for name in names.iter().filter(|name| !name.is_empty()) {
                    if !self.valid(name) && !(name == &default && fallback) {
                        let hint = if fallback {
                            format!(" — did you mean '{default}'?")
                        } else {
                            String::new()
                        };
                        warnings.push(format!(
                            "platform '{platform}' references unknown toolset '{name}'{hint}"
                        ));
                    } else if toolset_allowed_for_platform(name, platform) {
                        usable = true;
                    } else {
                        warnings.push(format!(
                            "toolset '{name}' is unavailable on platform '{platform}'"
                        ));
                    }
                }
            } else {
                usable = fallback;
                let action = if fallback {
                    "falling back to"
                } else {
                    "unknown default"
                };
                warnings.push(format!(
                    "platform '{platform}' has an invalid toolset list — {action} '{default}'"
                ));
            }
            if !usable {
                let reason = if empty {
                    "an empty selection"
                } else {
                    "no valid toolsets"
                };
                warnings.push(format!(
                    "platform '{platform}' has {reason}. Run `amateras tools` to reconfigure."
                ));
            }
            any |= usable;
        }
        if !any {
            warnings.push("platform_toolsets resolves to zero valid toolsets".into());
        }
        warnings
    }
}

crate::hermes_cli::config::readers! {
    Config {
        mcp_servers,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        mcp_servers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quoted_names_do_not_evaluate_expressions() {
        let value = json!("['file', 'mcp-a,b', ]");
        assert_eq!(
            parse_platform_toolsets_value(&value).unwrap(),
            ["file", "mcp-a,b"]
        );
        assert!(parse_platform_toolsets_value(&json!("[call()]")).is_none());
    }

    #[test]
    fn diagnostics_and_runtime_agree_on_quoted_lists() {
        let config = json!({
            "platform_toolsets":{"slack":"['file','no_mcp']"},
            "mcp_servers":{"build":{"enabled":true}}
        });
        let catalog = Toolsets::builtin();
        let platforms = PlatformRegistry::default();
        let resolver = saved_toolset_resolver(
            &config,
            &catalog,
            &platforms,
            None,
            &Names::new(),
            &Names::new(),
        );
        let warnings = crate::hermes_cli::config_check_diagnostics::check_saved_config(
            &config,
            &resolver,
            &Names::new(),
            &[],
            |_| false,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let selection = catalog.for_platform(&config, "slack", true);
        assert_eq!(selection.enabled.unwrap(), Names::from(["file".into()]));
        assert!(selection.disabled.contains("mcp-build"));
    }

    #[test]
    fn disabled_servers_remain_known_but_empty_selections_warn() {
        let config = json!({"mcp_servers":{"x":{"enabled":false}}});
        let catalog = Toolsets::builtin();
        let platforms = PlatformRegistry::default();
        let resolver = saved_toolset_resolver(
            &config,
            &catalog,
            &platforms,
            None,
            &Names::new(),
            &Names::new(),
        );
        let valid = json!({"slack":["mcp-x","no_mcp"],"teams":["amateras-teams"]});
        assert!(resolver.validate_platform_toolsets(&valid).is_empty());
        let warnings = resolver.validate_platform_toolsets(&json!({"slack":[]}));
        assert_eq!(warnings.len(), 2);
    }
}
