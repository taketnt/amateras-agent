use serde_json::Value;
pub fn destination_key(runtime: &Value) -> (&str, &str) {
    let route = runtime["base_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| runtime["provider"].as_str())
        .unwrap_or_default();
    (
        route.trim().trim_end_matches('/'),
        runtime["model"].as_str().unwrap_or_default().trim(),
    )
}
pub fn merge_same_role_messages(messages: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for msg in messages {
        if let Some(prev) = out
            .last_mut()
            .filter(|last| last["role"] == "user" && msg["role"] == "user")
        {
            if let Some(content) =
                super::agent_runtime_helpers::merge_user_content(&prev["content"], &msg["content"])
            {
                prev["content"] = content;
                continue;
            }
        }
        out.push(msg.clone());
    }
    out
}

crate::native::inputs::fields! {
    Message {
        content => "",
        role,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        model || "",
        provider || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Runtime {
        base_url_or_provider ["base_url", "provider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prev {
        content => "",
        role,
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_user ["role"] eq => "user",
    }
    Prev {
        role_is_user ["role"] eq => "user",
    }
}

crate::native::inputs::normalized! {
    Runtime {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim false true => "",
    }
}
