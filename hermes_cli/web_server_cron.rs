use serde_json::Value;
pub fn optional_text(text: &str, strip_slash: bool) -> Option<&str> {
    let s = text.trim();
    let s = if strip_slash {
        s.trim_end_matches('/')
    } else {
        s
    };
    (!s.is_empty()).then_some(s)
}
pub fn string_list(value: &Value, keep_empty: bool) -> Option<Vec<String>> {
    let values: Vec<_> = match value {
        Value::String(s) => s.split([',', '\n']).collect(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let checked: Vec<_> = values
        .into_iter()
        .filter_map(|s| optional_text(s, false))
        .map(str::to_owned)
        .collect();
    (keep_empty || !checked.is_empty()).then_some(checked)
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        cron_provider ["cron", "provider"] => "",
    }
    ProfileCfg {
        platforms_api_server_extra ["platforms", "api_server", "extra"],
    }
}

crate::native::inputs::fields! {
    Body {
        claimed,
        error || "cron run refused by the gateway",
    }
    Extra {
        port || 0,
    }
}

pub const FIRE_HANDOFF_TIMEOUT_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        enabled_toolsets,
    }
    Profile {
        name || "",
    }
}

crate::native::inputs::required! {
    Updates {
        enabled_toolsets,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Updates {
        enabled_toolsets ["enabled_toolsets"],
        pinned ["pinned"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        desired_state,
    }
    Effective {
        base_url,
        deliver,
        failure_deliver,
        prompt,
        provider,
    }
    Extra {
        key,
    }
    Job {
        no_agent,
        prompt,
        script,
        skill,
        skills,
    }
}

crate::native::inputs::edits! {
    Updates {
        pop_enabled_toolsets remove ["enabled_toolsets"],
    }
}

crate::native::inputs::checks! {
    Data {
        desired_state_is_stopped ["desired_state"] eq => "stopped",
    }
    Job {
        has_no_agent ["no_agent"] truthy,
    }
}
