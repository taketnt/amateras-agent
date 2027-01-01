//! Allowlisted display only. Never print arbitrary strings, paths, URLs or map keys.
use serde_json::Value;

fn present(v: &Value) -> &'static str {
    match v {
        Value::String(s) if !s.trim().is_empty() => "configured",
        Value::Object(o) if !o.is_empty() => "configured",
        _ => "not set",
    }
}

fn flag(value: &Value, fallback: bool) -> &'static str {
    if value.as_bool().unwrap_or(fallback) {
        "on"
    } else {
        "off"
    }
}

fn ratio(value: &Value, default: f64) -> String {
    let n = value
        .as_f64()
        .filter(|x| (0.0..=1.0).contains(x))
        .unwrap_or(default);
    format!("{:.0}%", n * 100.0)
}

pub fn show_config(config: &Value) -> String {
    let defaults = super::config_defaults::default_config();
    let number = |path: &str, fallback| {
        config
            .pointer(path)
            .and_then(Value::as_u64)
            .or_else(|| defaults.pointer(path).and_then(Value::as_u64))
            .unwrap_or(fallback)
    };
    let display = &config["display"];
    let terminal = &config["terminal"];
    let compression = &config["compression"];
    let backend = match terminal["backend"].as_str() {
        Some("local") | None => "local",
        Some("docker") => "docker",
        Some("ssh") => "ssh",
        _ => "configured",
    };
    let mut lines = vec![
        "Amateras configuration".to_owned(),
        format!("Model: {}", present(&config["model"])),
        format!("Max turns: {}", number("/agent/max_turns", 0)),
        "Display".into(),
        format!("  Personality: {}", present(&display["personality"])),
        format!("  Reasoning: {}", flag(&display["show_reasoning"], true)),
        format!(
            "  Bell: complete={}, prompt={}",
            flag(&display["bell_on_complete"], false),
            flag(&display["bell_on_prompt"], false)
        ),
        format!(
            "  User preview: first {} line(s), last {} line(s)",
            number("/display/user_message_preview/first_lines", 2),
            number("/display/user_message_preview/last_lines", 2)
        ),
        "Terminal".into(),
        format!("  Backend: {backend}"),
        format!("  Working dir: {}", present(&terminal["cwd"])),
        format!("  Timeout: {}s", number("/terminal/timeout", 60)),
        "Context Compression".into(),
        format!("  Enabled: {}", flag(&compression["enabled"], true)),
    ];
    if compression["enabled"] != false {
        lines.push(format!(
            "  Threshold: {}",
            ratio(&compression["threshold"], 0.5)
        ));
        if let Some(n) = compression["threshold_tokens"].as_u64().filter(|n| *n > 0) {
            lines.push(format!("  Token cap: {n} tokens"));
        }
        lines.push(format!(
            "  Target ratio: {}",
            ratio(&compression["target_ratio"], 0.2)
        ));
        lines.push(format!(
            "  Protect last: {} messages",
            number("/compression/protect_last_n", 20)
        ));
        lines.push(format!(
            "  Protect first: {} messages",
            number("/compression/protect_first_n", 3)
        ));
        lines.push(format!(
            "  Model: {}",
            present(&config["auxiliary"]["compression"]["model"])
        ));
    }
    lines.push(format!(
        "Vision override: {}",
        present(&config["auxiliary"]["vision"]["model"])
    ));
    lines.join("\n")
}

crate::hermes_cli::config::readers! {
    Config {
        model => "not set",
        agent => {},
        display => {},
        terminal => {},
        compression => {},
        auxiliary_compression ["auxiliary", "compression"] => {},
        auxiliary_vision ["auxiliary", "vision"] => {},
        timezone => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        bell_on_complete => false,
        bell_on_prompt => false,
        personality || "none",
        show_reasoning => true,
        user_message_preview => {},
    }
    Terminal {
        cwd => ".",
        vercel_image,
        vercel_runtime,
    }
}

crate::native::inputs::required! {
    Var {
        key,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Terminal {
        vercel_runtime_or_vercel_image ["vercel_runtime", "vercel_image"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AuxComp {
        model => "",
        provider => "auto",
    }
    Compression {
        enabled => true,
        protect_first_n => 3,
        protect_last_n => 20,
        target_ratio => 0.20,
        threshold => 0.50,
        threshold_tokens,
    }
    Config {
        agent => {},
        auxiliary => {},
        compression => {},
        display => {},
        model => "not set",
        terminal => {},
        timezone => "",
    }
    Ump {
        first_lines => 2,
        last_lines => 2,
    }
    Var {
        skill => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn never_echo_free_text() {
        let out = show_config(&json!({"model":{"api_key":"PRIVATE"},"PRIVATE":1,
            "terminal":{"backend":"PRIVATE","cwd":"https://PRIVATE","timeout":"PRIVATE"},
            "display":{"personality":"PRIVATE","show_reasoning":"PRIVATE"},
            "auxiliary":{"compression":{"model":"PRIVATE"}},"compression":{"threshold":0.7}}));
        assert!(!out.contains("PRIVATE"));
        assert!(out.contains("70%"));
    }

    #[test]
    fn hide_disabled_details() {
        assert!(!show_config(&json!({"compression":{"enabled":false}})).contains("Threshold:"));
    }
}
