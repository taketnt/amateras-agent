//! Capability review, interactive consent and legacy override decisions.
use super::plugin_capabilities::{
    capability_disclosure, child, granted_capabilities, parse_declared_capabilities,
    pending_capabilities, plugin_capability_granted, record_consent, CAPABILITY_REGISTRY,
};
use serde_json::{json, Value};

pub fn declared_capabilities_from_manifest(manifest: &Value) -> Vec<String> {
    parse_declared_capabilities(&manifest["capabilities"])
}

fn key(manifest: &Value) -> Option<&str> {
    manifest["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| manifest["name"].as_str())
}

pub fn declared_capabilities_for_key(id: &str, manifests: &[Value]) -> Vec<String> {
    manifests
        .iter()
        .find(|m| key(m) == Some(id))
        .map(declared_capabilities_from_manifest)
        .unwrap_or_default()
}

pub trait Console {
    fn interactive(&self) -> bool;
    fn show(&mut self, text: &str);
    fn ask_yes(&mut self, text: &str) -> bool;
    fn persist(&mut self, config: &Value) -> Result<(), String>;
}

pub fn run_capability_consent(
    console: &mut impl Console,
    config: &mut Value,
    plugin: &str,
    manifest: &Value,
    context: &str,
    utc: &str,
) -> Result<bool, String> {
    if key(manifest) != Some(plugin) || plugin.trim().is_empty() {
        return Err("plugin identity mismatch".into());
    }
    let declared = declared_capabilities_from_manifest(manifest);
    let pending = pending_capabilities(plugin, &declared, config);
    if !pending.is_empty() {
        let verb = if context == "install" {
            "requests"
        } else {
            "now requests"
        };
        console.show(&format!(
            "Plugin {plugin} {verb} the following capabilities:"
        ));
        let disclosure = capability_disclosure(manifest);
        for cap in &pending {
            let description = disclosure["descriptions"][cap.as_str()]
                .as_str()
                .unwrap_or_default();
            console.show(&format!("  {cap} — {description}"));
        }
        console.show("These grants trust the plugin author. Plugins run in the host process.");
        if !console.interactive() {
            console.show(&format!("Non-interactive session: no new grants. Review with amateras plugins capabilities {plugin}."));
            return Ok(false);
        }
        if !console.ask_yes("Grant these capabilities? [y/N] ") {
            console.show("Declined. The requested capabilities remain off.");
            return Ok(false);
        }
    }
    if !declared.is_empty() {
        record_consent(config, plugin, &pending, &declared, utc, |cfg| {
            console.persist(cfg)
        })?;
    }
    if !pending.is_empty() {
        console.show(&format!("Granted: {}", pending.join(", ")));
    }
    Ok(true)
}

pub fn cmd_capabilities(
    name: Option<&str>,
    manifests: &[Value],
    config: &Value,
) -> Result<String, String> {
    let mut rows = Vec::new();
    for manifest in manifests {
        let Some(id) = key(manifest) else { continue };
        if name.is_some_and(|wanted| wanted != id && manifest["name"] != wanted) {
            continue;
        }
        let declared = declared_capabilities_from_manifest(manifest);
        let granted = granted_capabilities(id, config);
        let mut effective: Vec<_> = CAPABILITY_REGISTRY
            .iter()
            .map(|spec| spec.0)
            .filter(|cap| plugin_capability_granted(id, cap, config))
            .collect();
        effective.sort_unstable();
        if declared.is_empty() && effective.is_empty() && name.is_none() {
            continue;
        }
        let source = manifest["source"].as_str().unwrap_or_default();
        let mut lines = vec![format!("{id} ({source})")];
        if declared.is_empty() {
            lines.push("  declared: (none)".into());
        }
        for cap in &declared {
            let mode = if granted.contains(cap) {
                "granted"
            } else if effective.contains(&cap.as_str()) {
                "granted (via legacy allow_* key — deprecated)"
            } else {
                "not granted"
            };
            lines.push(format!("  {cap}: {mode}"));
        }
        for cap in effective {
            if !declared.iter().any(|d| d == cap) {
                lines.push(format!("  {cap}: granted (not declared in manifest)"));
            }
        }
        rows.push(lines.join("\n"));
    }
    if rows.is_empty() {
        if let Some(name) = name {
            return Err(format!("Unknown plugin: {name}"));
        }
        return Ok("No plugins declare or hold capabilities.".into());
    }
    rows.sort();
    Ok(rows.join("\n"))
}

pub fn resolve_tool_override_grant(
    console: &mut impl Console,
    config: &mut Value,
    plugin: &str,
    explicit: Option<bool>,
) -> Result<bool, String> {
    if plugin.trim().is_empty() {
        return Err("invalid plugin".into());
    }
    let permit = explicit.unwrap_or_else(|| {
        console.interactive()
            && console
                .ask_yes("Allow replacing built-in tools and intercepting their inputs? [y/N] ")
    });
    let mut next = config.clone();
    let entry = child(child(child(&mut next, "plugins"), "entries"), plugin);
    entry["allow_tool_override"] = json!(permit);
    console.persist(&next)?;
    *config = next;
    Ok(permit)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Screen(bool);
    impl Console for Screen {
        fn interactive(&self) -> bool {
            self.0
        }
        fn show(&mut self, _: &str) {}
        fn ask_yes(&mut self, _: &str) -> bool {
            assert!(self.0);
            true
        }
        fn persist(&mut self, _: &Value) -> Result<(), String> {
            Err("read only".into())
        }
    }

    #[test]
    fn no_implicit_grant_or_partial_commit() {
        let mut cfg = json!({});
        let manifest = json!({"name":"p","capabilities":["conversation.cards"]});
        for tty in [false, true] {
            let result = run_capability_consent(
                &mut Screen(tty),
                &mut cfg,
                "p",
                &manifest,
                "install",
                "now",
            );
            assert_ne!(result, Ok(true));
            assert_eq!(cfg, json!({}));
        }
    }

    #[test]
    fn legacy_grants_visible() {
        let cfg = json!({"plugins":{"entries":{"p":{"allow_tool_override":true}}}});
        let plugins = [json!({"name":"p","capabilities":["tools.override"]})];
        assert!(cmd_capabilities(None, &plugins, &cfg)
            .unwrap()
            .contains("deprecated"));
        assert!(cmd_capabilities(Some("missing"), &plugins, &cfg).is_err());
    }
}
