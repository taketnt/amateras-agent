//! Safe machine facts supplied by the host. The account name stays out of the model snapshot.
use crate::session_rules::onboarding_flow::Facts;
use serde_json::Value;

pub fn read_facts(
    host: &Value,
    facts_source: &str,
    locale: Option<&str>,
    plugins: &[String],
    tours: bool,
) -> Facts {
    let machine = &host["machine"];
    let mut facts = Facts::new(match machine["os_family"].as_str() {
        Some("darwin" | "macos") => "macos",
        Some("win32" | "windows") => "windows",
        _ => "linux",
    });
    facts.arch = machine["native_arch"].as_str().unwrap_or_default().into();
    facts.machine_kind = host["machine_kind"].as_str().unwrap_or("computer").into();
    facts.nvidia_platform = host["nvidia_platform"].as_str().map(str::to_owned);
    facts.facts_source = if facts_source == "remote" {
        "remote"
    } else {
        "local"
    }
    .into();
    facts.locale = locale
        .filter(|s| !s.is_empty())
        .or_else(|| host["locale"].as_str())
        .map(str::to_owned);
    facts.plugins = plugins.to_vec();
    facts.tours = tours;
    facts
}
pub fn suggested_name(host: &Value) -> Option<&str> {
    host["full_name"].as_str()
}
#[test]
fn card_only() {
    let host =
        serde_json::json!({"machine":{"os_family":"darwin"},"full_name":"Alex","locale":"en"});
    let facts = read_facts(&host, "remote", Some("ja"), &[], false);
    assert_eq!(facts.os, "macos");
    assert_eq!(facts.locale.as_deref(), Some("ja"));
    assert_eq!(suggested_name(&host), Some("Alex"));
    assert!(facts.stored().get("full_name").is_none());
}

crate::native::inputs::required! {
    Host {
        locale,
        machine,
        machine_kind,
        nvidia_platform,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Machine {
        native_arch => "",
        os_family => "",
    }
}
