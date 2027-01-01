use serde_json::Value;
pub fn declares(entry: &Value) -> bool {
    entry["declares_credential"].as_bool().unwrap_or_else(|| {
        ["api_key", "key_env", "api_key_env", "key_cmd"]
            .iter()
            .any(|k| entry[*k].as_str().is_some_and(|s| !s.trim().is_empty()))
    })
}
pub fn owns(entry: &Value, source: &str) -> bool {
    if matches!(
        super::credential_source::Source::parse(source),
        super::credential_source::Source::Manual
    ) {
        return true;
    }
    let Some(name) = source.strip_prefix("env:") else {
        return false;
    };
    !name.is_empty()
        && ["key_env", "api_key_env"]
            .iter()
            .any(|k| entry[*k].as_str().is_some_and(|v| v.trim() == name))
}
pub fn eligible(config: &Value, source: &str, address: &str) -> bool {
    let Some(target) = config["base_url"].as_str() else {
        return false;
    };
    super::credential_pool::providers::serves(address, target)
        && (!declares(config) || owns(config, source))
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
    }
    Model {
        base_url,
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        base_url,
        provider,
        requested_provider,
    }
}

crate::native::inputs::required! {
    Owner {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Identities {
        custom ["custom"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        key_env,
    }
    Config {
        model,
    }
    Entry {
        key_cmd || "",
    }
    Holder {
        name || "",
        provider_key || "",
    }
    Owner {
        name,
        provider_key || "",
    }
}

crate::native::inputs::checks! {
    Snap {
        provider_is_openrouter ["provider"] eq => "openrouter",
    }
}

crate::native::inputs::normalized! {
    Entry {
        key_cmd_strip ["key_cmd"] trim true true => "",
        name_strip ["name"] trim true true => "",
    }
    Model {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Owner {
        provider_key_strip ["provider_key"] trim true true => "",
    }
    Snap {
        requested_provider_strip_lower ["requested_provider"] trim_lower true true => "openrouter",
    }
}
