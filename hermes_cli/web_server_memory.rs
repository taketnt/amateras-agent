use serde_json::Value;
pub fn string_list(value: &Value) -> Vec<String> {
    if !value.is_array() {
        return Vec::new();
    }
    super::web_server_cron::string_list(value, true).unwrap_or_default()
}
pub fn provider_schema(fields: &Value) -> Vec<&Value> {
    fields
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item.is_object())
        .collect()
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        plugins,
    }
    MemoryCfg {
        provider_config,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Field {
        default_field ["default"] => "",
        options => [],
        required,
        when,
    }
    Manifest {
        external_dependencies || [],
        requires_env,
    }
    Raw {
        choices,
        description || "",
        env_var || "",
        kind,
        label,
        maximum,
        minimum,
        options || [],
        placeholder || "",
        required => false,
        step,
        type_field ["type"] || "",
        url || "",
        when,
    }
}

crate::native::inputs::required! {
    Field {
        key,
        kind,
    }
    Opt {
        value,
    }
    Row {
        available,
        missing,
        name,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Raw {
        choices_or_options ["choices", "options"],
        kind_or_type ["kind", "type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        memory,
        plugins,
    }
    Dep {
        check || "",
        install || "",
    }
    Field {
        env_key ["_env_key"],
    }
    Mem {
        provider,
    }
    MemoryCfg {
        provider_config,
    }
    Raw {
        key || "",
    }
    Setup {
        dependencies_installed => true,
        external_dependencies || [],
    }
}

crate::native::inputs::assign! {
    Setup {
        set_dependencies_installed ["dependencies_installed"],
    }
}

crate::native::inputs::checks! {
    Field {
        has_required ["required"] truthy,
    }
}

crate::native::inputs::normalized! {
    Dep {
        check_strip ["check"] trim true true => "",
        install_strip ["install"] trim true true => "",
    }
    Raw {
        key_strip ["key"] trim true true => "",
        type_field_strip_lower ["type"] trim_lower false true => "",
    }
}
