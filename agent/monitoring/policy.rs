//! Install identity is local. The host supplies UUID entropy and atomic persistence.
use serde_json::{json, Value};
fn existing(cfg: &Value) -> Option<String> {
    cfg["monitoring"]["install_id"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .map(str::to_owned)
}
pub fn ensure_install_id(
    config: &mut Value,
    random: impl FnOnce() -> [u8; 16],
    persist_if_missing: impl FnOnce(&str) -> Option<String>,
) -> String {
    if let Some(id) = existing(config) {
        return id;
    }
    let mut bytes = random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let v = u128::from_be_bytes(bytes);
    let minted = format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        v >> 96,
        (v >> 80) & 65535,
        (v >> 64) & 65535,
        (v >> 48) & 65535,
        v & 0xffffffffffff
    );
    let id = persist_if_missing(&minted)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(minted);
    if config.is_object() && config["monitoring"].is_null() {
        config["monitoring"] = json!({});
    }
    if config["monitoring"].is_object() {
        config["monitoring"]["install_id"] = json!(id);
    }
    id
}

crate::hermes_cli::config::readers! {
    Config {
        monitoring,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Slot {
        install_id || "",
    }
}

crate::native::inputs::required! {
    Config {
        monitoring,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        monitoring,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_monitoring insert ["monitoring"] => {},
    }
    Fresh {
        setdefault_monitoring insert ["monitoring"] => {},
    }
}

crate::native::inputs::assign! {
    Slot {
        set_install_id ["install_id"],
    }
}

crate::native::inputs::normalized! {
    Slot {
        install_id_strip ["install_id"] trim true true => "",
    }
}
