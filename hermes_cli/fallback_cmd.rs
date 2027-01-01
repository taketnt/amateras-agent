//! Manage a profile's fallback list without switching its primary route.
use super::{
    fallback_check::{cmd_fallback_check, DiagnosticHost},
    fallback_config::{declarations, field, identity, route},
    model_setup::SetupHost,
};
use serde_json::{json, Value};

pub trait FallbackHost: SetupHost + DiagnosticHost {
    /// The picker returns a temporary selection. It must not write primary
    /// configuration, activate a credential, or start a provider.
    fn pick_local(&mut self) -> Result<Option<Value>, String>;
    fn select_removal(&mut self, labels: &[String]) -> Option<usize>;
    fn confirm_clear(&mut self, labels: &[String]) -> bool;
    fn authorize_edit(&self) -> bool;
}

fn extract(cfg: &Value) -> Option<Value> {
    let provider = field(cfg, "provider");
    let mut model = field(cfg, "default");
    if model.is_empty() {
        model = field(cfg, "model");
    }
    if provider.is_empty() || model.is_empty() {
        return None;
    }
    let mut result = json!({"provider":provider,"model":model});
    for name in ["base_url", "api_mode"] {
        if let Some(value) = cfg.get(name) {
            result[name] = value.clone();
        }
    }
    Some(result)
}

fn display(row: &Value) -> String {
    let endpoint = crate::providers::base::hostname(field(row, "base_url"))
        .map(|s| format!("  [{s}]"))
        .unwrap_or_default();
    format!(
        "{}  (via {}){endpoint}",
        field(row, "model"),
        field(row, "provider")
    )
}

fn same(a: &Value, b: &Value) -> bool {
    let (pa, ma, ua) = identity(a);
    let (pb, mb, ub) = identity(b);
    pa == pb && ma == mb && (ua == ub || (pa != "custom" && (ua.is_empty() || ub.is_empty())))
}

fn list(cfg: &Value, status: &str) -> Value {
    let (rows, dropped) = declarations(cfg);
    let labels: Vec<_> = rows.iter().map(display).collect();
    let primary = extract(&cfg["model"])
        .and_then(|v| route(&v).ok())
        .as_ref()
        .map(display);
    json!({"status":status,"primary":primary,"chain":labels,"dropped_entries":dropped})
}

pub fn cmd_fallback(
    host: &mut impl FallbackHost,
    command: &str,
    live: bool,
) -> Result<Value, String> {
    let mut config = host.load_config()?;
    if !config.is_object() {
        return Err("Invalid configuration document".into());
    }
    match command {
        "" | "list" | "ls" => return Ok(list(&config, "listed")),
        "check" => return Ok(cmd_fallback_check(&config, live, host)),
        "add" | "remove" | "rm" | "clear" => {}
        _ => return Err("Use list, add, remove, clear or check".into()),
    }
    if !host.authorize_edit() {
        return Err("Fallback edits not authorized".into());
    }
    let (mut chain, dropped) = declarations(&config);
    if !dropped.is_empty() {
        return Err("Repair unusable declarations before editing the fallback list".into());
    }
    let labels: Vec<_> = chain.iter().map(display).collect();
    let status = match command {
        "add" => {
            let Some(selection) = host.pick_local()? else {
                return Ok(list(&config, "cancelled"));
            };
            let Some(row) = extract(&selection) else {
                return Ok(list(&config, "cancelled"));
            };
            let clean = route(&row)?;
            if extract(&config["model"]).is_some_and(|primary| same(&primary, &clean))
                || config["model"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(field(&clean, "model")))
            {
                return Ok(list(&config, "primary"));
            }
            if chain.iter().any(|r| same(r, &clean)) {
                return Ok(list(&config, "duplicate"));
            }
            chain.push(clean);
            "added"
        }
        _ if chain.is_empty() => return Ok(list(&config, "empty")),
        "remove" | "rm" => {
            let Some(index) = host.select_removal(&labels).filter(|&i| i < chain.len()) else {
                return Ok(list(&config, "cancelled"));
            };
            chain.remove(index);
            "removed"
        }
        _ => {
            if !host.confirm_clear(&labels) {
                return Ok(list(&config, "cancelled"));
            }
            chain.clear();
            "cleared"
        }
    };
    if !host.authorize_edit() || host.load_config()? != config {
        return Err("Configuration or authorization changed during selection".into());
    }
    config["fallback_providers"] = Value::Array(chain);
    config
        .as_object_mut()
        .expect("checked configuration")
        .remove("fallback_model");
    host.save_config(&config)?;
    Ok(list(&config, status))
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        provider,
        default,
        model,
    }
    Config {
        model,
    }
    AfterCfg {
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AfterCfg {
        model,
    }
    Config {
        model,
    }
    ModelCfg {
        default_field ["default"],
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_model remove ["model"] => null,
    }
    Config {
        pop_fallback_model remove ["fallback_model"] => null,
    }
    Store {
        pop_active_provider remove ["active_provider"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_model ["model"],
    }
    Config {
        set_fallback_providers ["fallback_providers"],
    }
    Store {
        set_active_provider ["active_provider"],
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        model_strip ["model"] trim false true => "",
        provider_strip ["provider"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host(Value);
    impl SetupHost for Host {
        fn load_config(&self) -> Result<Value, String> {
            Ok(self.0.clone())
        }
        fn save_config(&mut self, cfg: &Value) -> Result<(), String> {
            self.0 = cfg.clone();
            Ok(())
        }
        fn deactivate_provider(&mut self) -> Result<(), String> {
            panic!("primary changed")
        }
    }
    impl DiagnosticHost for Host {
        fn credentials_ready(&self, _: &Value) -> Option<bool> {
            None
        }
    }
    impl FallbackHost for Host {
        fn pick_local(&mut self) -> Result<Option<Value>, String> {
            Ok(Some(
                json!({"provider":"custom","default":"m","api_key":"hidden"}),
            ))
        }
        fn select_removal(&mut self, _: &[String]) -> Option<usize> {
            Some(0)
        }
        fn confirm_clear(&mut self, _: &[String]) -> bool {
            false
        }
        fn authorize_edit(&self) -> bool {
            true
        }
    }

    #[test]
    fn local_edit_preserves_primary_and_cancels_clear() {
        let mut host = Host(json!({"model":{"provider":"custom","default":"primary"},
            "fallback_model":{"provider":"anthropic","model":"old"}}));
        assert_eq!(
            cmd_fallback(&mut host, "add", false).unwrap()["status"],
            "added"
        );
        assert!(host.0.get("fallback_model").is_none());
        assert!(!host.0.to_string().contains("hidden"));
        assert_eq!(
            cmd_fallback(&mut host, "add", false).unwrap()["status"],
            "duplicate"
        );
        assert_eq!(
            cmd_fallback(&mut host, "clear", false).unwrap()["status"],
            "cancelled"
        );
        assert_eq!(
            cmd_fallback(&mut host, "rm", false).unwrap()["chain"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(host.0["model"]["default"], "primary");
    }
}
