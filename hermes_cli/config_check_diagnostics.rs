use super::config_issues::ConfigIssue;
use std::collections::BTreeSet;

pub struct BundledPlatform {
    pub name: String,
    pub manifest_name: String,
    pub required: Vec<String>,
}

pub fn check_saved_config(
    config: &serde_json::Value,
    resolver: &super::toolset_validation::Resolver<'_>,
    disabled: &BTreeSet<String>,
    platforms: &[BundledPlatform],
    configured: impl Fn(&str) -> bool,
) -> Vec<String> {
    let warnings = resolver.validate_platform_toolsets(&config["platform_toolsets"]);
    check_config(config, warnings, disabled, platforms, configured)
}

pub fn check_config(
    config: &serde_json::Value,
    toolset_issues: Vec<String>,
    disabled: &BTreeSet<String>,
    platforms: &[BundledPlatform],
    configured: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut issues = Vec::new();
    super::config_value_checks::validate_voice(config, &mut issues);
    config_check_diagnostics(toolset_issues, &issues, disabled, platforms, configured)
}

/// Accept validation results from the runtime without reading or printing credentials.
pub fn config_check_diagnostics(
    mut toolset_issues: Vec<String>,
    voice_issues: &[ConfigIssue],
    disabled: &BTreeSet<String>,
    platforms: &[BundledPlatform],
    configured: impl Fn(&str) -> bool,
) -> Vec<String> {
    for issue in voice_issues {
        toolset_issues.push(format!("{}. {}.", issue.message, issue.hint));
    }
    for plugin in platforms {
        let key = format!("platforms/{}", plugin.name);
        if (disabled.contains(&key) || disabled.contains(&plugin.manifest_name))
            && !plugin.required.is_empty()
            && plugin.required.iter().all(|name| configured(name))
        {
            toolset_issues.push(format!(
                "platform plugin '{key}' is disabled while its required credentials are configured. Run `amateras plugins enable {key}` if you want it active."
            ));
        }
    }
    toolset_issues
}

crate::hermes_cli::config::readers! {
    Config {
        platform_toolsets,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        platform_toolsets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermes_cli::config_issues::issue;

    #[test]
    fn credentials_must_all_be_present() {
        let mut voice = Vec::new();
        issue(&mut voice, "warning", "invalid voice", "check settings");
        let plugins = [BundledPlatform {
            name: "slack".into(),
            manifest_name: "slack".into(),
            required: vec!["A".into(), "B".into()],
        }];
        let disabled = BTreeSet::from(["slack".into()]);
        let check =
            |b| config_check_diagnostics(vec![], &voice, &disabled, &plugins, |k| k == "A" || b);
        assert_eq!(check(false), ["invalid voice. check settings."]);
        assert!(check(true)[1].contains("amateras plugins enable platforms/slack"));
    }
}
