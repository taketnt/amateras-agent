use serde_json::Value;
use std::collections::BTreeSet;
pub fn required_environment_variables(meta: &Value) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in [
        &meta["required_environment_variables"],
        &meta["setup"]["collect_secrets"],
        &meta["prerequisites"]["env_vars"],
    ] {
        let entries = raw
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(raw));
        for item in entries {
            let Some(name) = item
                .as_str()
                .or_else(|| item["name"].as_str())
                .or_else(|| item["env_var"].as_str())
                .map(str::trim)
            else {
                continue;
            };
            if crate::agent::secret_sources::base::valid_name(name) && seen.insert(name) {
                names.push(name.into())
            }
        }
    }
    names
}
pub fn missing(meta: &Value, available: &BTreeSet<String>) -> Vec<String> {
    required_environment_variables(meta)
        .into_iter()
        .filter(|name| !available.contains(name))
        .collect()
}

crate::native::records::labels! {
    pub enum SkillReadinessStatus {
        Available => "available",
        SetupNeeded => "setup_needed",
        Unsupported => "unsupported",
    }
}

pub fn matches_remote_env_backends(value: &str) -> bool {
    matches!(
        value,
        "docker" | "modal" | "ssh" | "daytona" | "vercel_sandbox"
    )
}

crate::native::patterns::compiled!(ENV_VAR_NAME_PATTERN, r#"^[A-Za-z_][A-Za-z0-9_]*$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        env_var || "",
        help,
        name,
        optional,
        prompt,
        provider_url,
        required_for,
        url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CallbackResult {
        skipped,
        success,
    }
}

crate::native::inputs::required! {
    Entry {
        name,
        prompt,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        help_or_provider_url_or_url ["help", "provider_url", "url"],
        name_or_env_var ["name", "env_var"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Frontmatter {
        prerequisites,
        required_environment_variables,
        setup,
    }
    Prereqs {
        env_vars,
    }
    Setup {
        help,
    }
}

crate::native::inputs::assign! {
    Normalized {
        set_help ["help"],
        set_optional ["optional"] => true,
        set_required_for ["required_for"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_optional ["optional"] truthy,
    }
}

crate::native::inputs::normalized! {
    Entry {
        env_var_strip ["env_var"] trim false true => "",
    }
}
