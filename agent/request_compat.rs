use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct RequestCompat {
    pub max_tokens_param: Option<String>,
    pub system_role: String,
    pub prompt_cache_key: bool,
    pub unsupported_params: BTreeSet<String>,
    pub stream_usage: Option<bool>,
}

pub(crate) fn host(url: &str) -> String {
    let Some((_, rest)) = url.trim().split_once("://") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub(crate) fn gemini_endpoint(url: &str) -> bool {
    let host = host(url);
    [
        "generativelanguage.googleapis.com",
        "aiplatform.googleapis.com",
    ]
    .iter()
    .any(|&h| host == h || host.ends_with(&format!(".{h}")))
}

pub fn resolve_request_compat(options: &Value) -> RequestCompat {
    let model = options["model"].as_str().unwrap_or_default();
    let provider = options["provider"].as_str().unwrap_or_default();
    let profile = &options["profile"];
    let role = options["role_model"]
        .as_str()
        .unwrap_or(model)
        .to_lowercase();
    let mut compat = RequestCompat {
        system_role: if role.contains("gpt-5") || role.contains("codex") {
            "developer"
        } else {
            "system"
        }
        .into(),
        max_tokens_param: super::provider_route_hooks::model_forces_max_completion_tokens(model)
            .then(|| "max_completion_tokens".to_owned()),
        unsupported_params: BTreeSet::new(),
        stream_usage: None,
        prompt_cache_key: if profile.is_null() {
            options["supports_prompt_cache_key"] == true
                || host(options["base_url"].as_str().unwrap_or_default()) == "api.openai.com"
        } else {
            profile["supports_prompt_cache_key"] == true
        },
    };
    let section = &options["config"]["model_overrides"][provider];
    let entry = section.get(model).or_else(|| {
        section
            .as_object()?
            .iter()
            .find(|(k, _)| *k != "_default" && k.eq_ignore_ascii_case(model))
            .map(|(_, v)| v)
    });
    for layer in [
        &profile["model_capabilities"][model],
        entry.unwrap_or(&Value::Null),
        &options["model_override"],
    ] {
        if let Some(v @ ("max_tokens" | "max_completion_tokens")) =
            layer["max_tokens_param"].as_str()
        {
            compat.max_tokens_param = Some(v.into())
        }
        if let Some(v @ ("system" | "developer")) = layer["system_role"].as_str() {
            compat.system_role = v.into()
        }
        if let Some(v) = layer["prompt_cache_key"].as_bool() {
            compat.prompt_cache_key = v
        }
        if let Some(v) = layer["stream_usage"].as_bool() {
            compat.stream_usage = Some(v)
        }
        if let Some(items) = layer["unsupported_params"].as_array() {
            if items
                .iter()
                .all(|i| i.as_str().is_some_and(|s| !s.is_empty()))
            {
                compat.unsupported_params = items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|&s| s != "model" && s != "messages")
                    .map(str::to_owned)
                    .collect();
            }
        }
    }
    compat
}

pub fn stream_usage_policy(options: &Value) -> (bool, bool) {
    let compat = resolve_request_compat(options);
    let remove =
        compat.stream_usage == Some(false) || compat.unsupported_params.contains("stream_options");
    let url = options["base_url"].as_str().unwrap_or_default();
    let native = gemini_endpoint(url)
        && !url
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase()
            .ends_with("/openai");
    (
        !remove && !native && options["_stream_options_unsupported"] != true,
        remove,
    )
}

pub fn apply_stream_policy(kwargs: &mut Value, options: &Value) {
    let (add, remove) = stream_usage_policy(options);
    if let Some(obj) = kwargs.as_object_mut() {
        if add {
            obj.insert(
                "stream_options".into(),
                serde_json::json!({"include_usage":true}),
            );
        } else if remove {
            obj.remove("stream_options");
        }
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        stream_usage,
    }
}

crate::native::inputs::required! {
    Inputs {
        base_url,
        model,
        profile,
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fields {
        max_tokens_param,
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_stream_options remove ["stream_options"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_stream_options ["stream_options"],
    }
}

crate::native::inputs::checks! {
    Fields {
        stream_usage_is_false ["stream_usage"] eq => false,
    }
}
