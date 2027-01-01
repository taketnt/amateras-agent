//! Route keys for trusted session metadata and filtered durable overrides.
use serde_json::{json, Map, Value};

pub fn is_path_unsafe(value: &str, strict: bool) -> bool {
    value.contains("..")
        || if strict {
            value.contains(['/', '\\'])
        } else {
            value.starts_with(['/', '\\'])
        }
        || (value.chars().next().is_some_and(char::is_alphabetic)
            && value.chars().nth(1) == Some(':'))
}

pub fn sanitize_prompt_pin(pin: &Value) -> Option<Value> {
    if pin["version"] != 1
        || !pin["redact_pii"].is_boolean()
        || !pin["context_prompt"].is_string()
        || pin["context_key"].as_str().is_none_or(str::is_empty)
        || ["channel_prompt", "parent_chat_id"]
            .iter()
            .any(|k| !pin[*k].is_null() && !pin[*k].is_string())
    {
        return None;
    }
    Some(
        json!({"version":1,"context_key":pin["context_key"],"context_prompt":pin["context_prompt"],"redact_pii":pin["redact_pii"],"channel_prompt":pin["channel_prompt"],"parent_chat_id":pin["parent_chat_id"]}),
    )
}

pub fn sanitize_model_override(input: &Value) -> Option<Value> {
    let mut fields = Map::new();
    for key in ["model", "provider", "base_url"] {
        if let Some(v) = input[key].as_str().filter(|s| !s.is_empty()) {
            fields.insert(key.into(), v.into());
        }
    }
    (!fields.is_empty()).then_some(Value::Object(fields))
}

fn field<'a>(source: &'a Value, k: &str) -> Option<&'a str> {
    source[k].as_str().filter(|s| !s.is_empty())
}

pub fn detached_route_of(source: &Value) -> Option<&str> {
    source["detached_route"].as_str()
}

/// Construct a logical key, never a filesystem path. Source and profile are trusted adapter fields.
pub fn build_session_key(
    source: &Value,
    group_sessions_per_user: bool,
    thread_sessions_per_user: bool,
    profile: Option<&str>,
) -> Option<String> {
    if let Some(route) = detached_route_of(source).filter(|s| !s.is_empty()) {
        return Some(route.into());
    }
    let namespace = match profile {
        None | Some("" | "default") => "main",
        Some("main") => "main~",
        Some(name) => name,
    };
    let platform = field(source, "platform")?;
    let kind = field(source, "chat_type").unwrap_or("dm");
    let dm = kind == "dm";
    let chat = field(source, "chat_id");
    let thread = field(source, "thread_id");
    let projected = if dm {
        None
    } else {
        field(source, "prospective_thread_id")
    };
    let slot = if thread.is_none() && projected.is_some() {
        "thread"
    } else {
        kind
    };
    let thread = thread.or(projected);
    let isolate = if dm {
        chat.is_none()
    } else {
        group_sessions_per_user
            && (thread.is_none() || thread_sessions_per_user)
            && source["shared_session"] != true
    };
    let participant = if isolate {
        field(source, "user_id_alt").or_else(|| field(source, "user_id"))
    } else {
        None
    };
    let mut parts = vec!["agent", namespace, platform, slot];
    if platform == "slack" {
        parts.extend(field(source, "scope_id"))
    }
    parts.extend(chat);
    parts.extend(
        if dm {
            [participant, thread]
        } else {
            [thread, participant]
        }
        .into_iter()
        .flatten(),
    );
    Some(parts.join(":"))
}

crate::native::records::labels! {
    pub enum Platform {
        Local => "local",
        Telegram => "telegram",
        Discord => "discord",
        Whatsapp => "whatsapp",
        WhatsappCloud => "whatsapp_cloud",
        Slack => "slack",
        Signal => "signal",
        Mattermost => "mattermost",
        Matrix => "matrix",
        Email => "email",
        Sms => "sms",
        Dingtalk => "dingtalk",
        ApiServer => "api_server",
        Webhook => "webhook",
        MsgraphWebhook => "msgraph_webhook",
        Feishu => "feishu",
        Wecom => "wecom",
        WecomCallback => "wecom_callback",
        Weixin => "weixin",
        Bluebubbles => "bluebubbles",
        Qqbot => "qqbot",
        Yuanbao => "yuanbao",
        Relay => "relay",
    }
}

pub fn lookup_chat_type_prefix(key: &str) -> Option<&'static str> {
    match key {
        "group" => Some("group: "),
        "channel" => Some("channel: "),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        active_turn_started_at,
        auto_thread_created => false,
        chat_type => "dm",
        display_name,
        guild_id,
        last_resume_marked_at,
        memory_flushed => false,
        metadata || {},
        model_override,
        origin,
        platform,
        prompt_pin,
        shared_session => false,
        transport_profile,
        yolo,
    }
}

crate::native::inputs::required! {
    Data {
        chat_id,
        created_at,
        platform,
        session_id,
        session_key,
        updated_at,
        yolo_toggle,
    }
    Result {
        yolo,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        yolo_toggle ["yolo_toggle"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pin {
        channel_prompt,
        context_key,
        context_prompt,
        parent_chat_id,
        redact_pii,
        version,
    }
}

crate::native::inputs::assign! {
    Plain {
        set_expiry_finalized ["expiry_finalized"],
        set_yolo ["yolo"],
    }
    Result {
        set_active_turn_started_at ["active_turn_started_at"],
        set_last_resume_marked_at ["last_resume_marked_at"],
        set_model_override ["model_override"],
        set_origin ["origin"],
        set_prompt_pin ["prompt_pin"],
        set_transport_profile ["transport_profile"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_platform ["platform"] truthy,
    }
}
