//! Shape provider-specific reasoning carriers before explicit transport conversion.
use super::reasoning_carriers::{shape_wire_carriers, CarrierKeys, ReplayFn};
use serde_json::Value;

pub struct ChatRoute<'a> {
    pub openai_client: bool,
    pub provider: &'a str,
    pub base_url: &'a str,
    pub gemini: bool,
    pub keep_fn_sig: bool,
}

pub fn prepare_chat_messages(
    mut kwargs: Value,
    route: &ChatRoute<'_>,
    keys: &CarrierKeys,
    replay: Option<&mut ReplayFn<'_>>,
    convert: impl FnOnce(Vec<Value>, &str, &str, &str) -> Result<Vec<Value>, String>,
) -> Result<Value, String> {
    if !route.openai_client || kwargs.get("messages").is_none() {
        return Ok(kwargs);
    }
    let messages = kwargs["messages"]
        .as_array()
        .ok_or("expected a messages array")?;
    let shaped = shape_wire_carriers(messages, keys, route.gemini, route.keep_fn_sig, replay);
    let model = kwargs["model"].as_str().unwrap_or_default();
    kwargs["messages"] = Value::Array(convert(shaped, model, route.base_url, route.provider)?);
    Ok(kwargs)
}

pub fn chat_metadata(mut metadata: Value) -> Value {
    if let Some(map) = metadata.as_object_mut() {
        map.insert("api_mode".into(), Value::from("chat_completions"));
    }
    metadata
}

crate::native::inputs::fields! {
    Kwargs {
        model,
    }
}

crate::native::inputs::required! {
    Kwargs {
        messages,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        messages ["messages"],
    }
}
