//! A background turn is a host-authorized plan, scoped to its originating chat.
use super::{
    bot_peer_notices::automatic_notices_allowed,
    media_repair::repair_explicit_computer_use_media_paths,
    stream_consumer_redact::redact_to_fixpoint,
};
use serde_json::{json, Value};
use std::ops::Range;

pub fn prompt_preview(prompt: &str, limit: usize) -> String {
    let text = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= limit {
        return text;
    }
    if limit == 0 {
        return String::new();
    }
    let prefix: String = text.chars().take(limit - 1).collect();
    format!("{}…", prefix.trim_end())
}

pub struct Task {
    pub id: String,
    pub source: Value,
    pub metadata: Value,
    pub model: String,
    pub prompt: String,
    pub images: Vec<String>,
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}
pub fn prepare(
    request: &Value,
    source: &Value,
    model: &str,
    authorized: bool,
    adapter_ready: bool,
    credentials_ready: bool,
    allowed_image: impl Fn(&str) -> bool,
) -> Result<Task, &'static str> {
    if !authorized || !automatic_notices_allowed(source) {
        return Err("not_authorized");
    }
    if !adapter_ready {
        return Err("no_adapter");
    }
    if !credentials_ready {
        return Err("gateway.background.no_credentials");
    }
    let id = request["task_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing_task")?;
    let prompt = request["prompt"].as_str().ok_or("missing_prompt")?;
    let list = |k: &str| {
        request[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let images = list("media_urls")
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| {
            (request["media_types"][i]
                .as_str()
                .is_some_and(|t| t.starts_with("image/"))
                && allowed_image(&s))
            .then_some(s)
        })
        .collect();
    let disabled = list("disabled_toolsets");
    let enabled = list("enabled_toolsets")
        .into_iter()
        .filter(|s| !disabled.contains(s))
        .collect();
    let metadata =
        json!({"thread_id":source["thread_id"],"reply_to_message_id":request["event_message_id"]});
    Ok(Task {
        id: id.into(),
        source: source.clone(),
        metadata,
        model: model.into(),
        prompt: prompt.into(),
        images,
        enabled,
        disabled,
    })
}
pub struct Reply {
    pub header: String,
    pub text: String,
    pub media: Vec<String>,
    pub no_response: bool,
}
impl Task {
    pub fn finish(
        &self,
        result: &Value,
        redact: &dyn Fn(&str) -> String,
        ranges: impl FnOnce(&str) -> Vec<Range<usize>>,
        extract: impl FnOnce(&str) -> (String, Vec<String>),
        allowed: impl Fn(&str) -> bool,
    ) -> Reply {
        let response = result["final_response"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| result["error"].as_str())
            .unwrap_or("");
        let messages = result["messages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let repaired = repair_explicit_computer_use_media_paths(response, messages, 0, ranges);
        let (text, files) = extract(&repaired);
        let media: Vec<_> = files.into_iter().filter(|f| allowed(f)).collect();
        let text = redact_to_fixpoint(&text, redact);
        let header = prompt_preview(&redact_to_fixpoint(&self.prompt, redact), 60);
        Reply {
            header,
            no_response: text.trim().is_empty() && media.is_empty(),
            text,
            media,
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        final_response => "",
        messages => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    TurnRoute {
        request_overrides,
        service_tier,
    }
}

crate::native::inputs::required! {
    Result {
        error,
    }
    TurnRoute {
        model,
        runtime,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pr {
        data_collection,
        ignore,
        only,
        order,
        require_parameters => false,
        sort,
    }
}
