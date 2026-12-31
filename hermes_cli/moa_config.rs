use serde_json::Value;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Privacy {
    #[default]
    Off,
    Display,
    Full,
}
pub fn coerce_privacy_filter(raw: &Value) -> Privacy {
    if raw == true {
        return Privacy::Full;
    }
    match raw
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "display" => Privacy::Display,
        "full" | "true" | "on" | "yes" | "1" => Privacy::Full,
        _ => Privacy::Off,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        default_preset,
    }
}
