//! Decide placement without creating an environment or crossing a sandbox boundary.
use serde_json::Value;
pub const GATEWAY: &str = "gateway";
pub const TERMINAL: &str = "terminal";
pub const REFUSED: &str = "refused";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub location: &'static str,
    pub backend: String,
    pub reason: &'static str,
}
pub fn resolve(
    cfg: &Value,
    backend: &str,
    plugin_streams: bool,
    plugin_isolated: bool,
) -> Placement {
    let setting = cfg["bot_desktop"]["placement"]
        .as_str()
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase();
    let (location, reason) = if backend == "local" {
        (GATEWAY, "local terminal uses the gateway host")
    } else if setting == GATEWAY {
        (GATEWAY, "")
    } else if matches!(backend, "docker" | "ssh") || (plugin_streams && !plugin_isolated) {
        (TERMINAL, "")
    } else if plugin_streams {
        (
            REFUSED,
            "isolated plugin cannot hand off the sandbox stream",
        )
    } else {
        (
            REFUSED,
            "desktop cannot run outside the selected sandbox without explicit gateway placement",
        )
    };
    Placement {
        location,
        backend: backend.to_owned(),
        reason,
    }
}
pub fn terminal_environment<T>(
    placement: &Placement,
    lookup: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    if placement.location != TERMINAL {
        return None;
    }
    lookup(&placement.backend)
}
crate::hermes_cli::config::readers! {
    Cfg {
        placement,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        placement || "auto",
    }
}

crate::native::inputs::normalized! {
    Cfg {
        placement_strip_lower ["placement"] trim_lower true true => "auto",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolation() {
        assert_eq!(
            resolve(&Value::Null, "docker", false, true).location,
            TERMINAL
        );
        assert_eq!(
            resolve(&Value::Null, "plugin", true, true).location,
            REFUSED
        );
        assert_eq!(
            resolve(&Value::Null, "plugin", true, false).location,
            TERMINAL
        );
        assert_eq!(
            resolve(&Value::Null, "unknown", false, false).location,
            REFUSED
        );
    }
}
