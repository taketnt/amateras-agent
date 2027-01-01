//! Only an explicit SDK call can request an authorized host completion.
use super::model::request_view;
use super::services::{Service, Services};
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub struct Image<'a> {
    pub mime: &'a str,
    pub data: &'a [u8],
}

pub enum Input<'a> {
    Text(&'a str),
    Image(Image<'a>),
}

#[derive(Default)]
pub struct Options<'a> {
    pub max_tokens: Option<u64>,
    pub task: Option<&'a str>,
    pub purpose: Option<&'a str>,
    pub temperature: Option<f64>,
    pub timeout: Option<f64>,
}

#[derive(Debug, PartialEq)]
pub struct Completion {
    pub text: String,
    pub model: String,
    pub parsed: Value,
    pub provider: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

pub fn with_images(messages: &[Value], images: &[Image<'_>]) -> Result<Vec<Value>, &'static str> {
    if messages.iter().any(|m| !m.is_object()) {
        return Err("expected message objects");
    }
    let mut sent = messages.to_vec();
    if images.is_empty() {
        return Ok(sent);
    }
    let mut parts = Vec::new();
    for Image { mime, data } in images {
        let block = json!({"image":{"source":{"bytes":data}}});
        let view = request_view(&json!({"messages":[{"content":[block]}]}))?;
        let encoded = view["messages"][0]["content"][0]["image"]["source"]["bytes"]
            .as_str()
            .ok_or("invalid image")?;
        let url = format!("data:{mime};base64,{encoded}");
        parts.push(json!({"type":"image_url","image_url":{"url":url}}));
    }
    if let Some(m) = sent.iter_mut().rev().find(|m| m["role"] == "user") {
        let mut content = match m["content"].take() {
            Value::String(s) => vec![json!({"type":"text","text":s})],
            Value::Array(a) => a,
            _ => Vec::new(),
        };
        content.extend(parts);
        m["content"] = Value::Array(content);
    } else {
        sent.push(json!({"role":"user","content":parts}));
    }
    Ok(sent)
}

pub fn blocks(inputs: &[Input<'_>]) -> Vec<Value> {
    inputs
        .iter()
        .map(|item| match item {
            Input::Text(text) => json!({"type":"text","text":text}),
            Input::Image(image) => {
                json!({"type":"image","data":image.data,"mime_type":image.mime})
            }
        })
        .collect()
}

pub struct Llm<'a>(pub Services<'a>);

impl Llm<'_> {
    fn call(&self, mut args: Value, options: &Options<'_>) -> Result<Value, &'static str> {
        if options.timeout.is_some_and(|v| !v.is_finite() || v <= 0.0)
            || options.temperature.is_some_and(|v| !v.is_finite())
        {
            return Err("invalid request options");
        }
        args["max_tokens"] = json!(options.max_tokens);
        args["task"] = json!(options.task);
        args["purpose"] = json!(options.purpose);
        args["temperature"] = json!(options.temperature);
        args["timeout"] = json!(options.timeout);
        self.0.invoke(Service::Models, &args)
    }

    pub fn complete(
        &self,
        messages: &[Value],
        images: &[Image<'_>],
        options: &Options<'_>,
    ) -> Result<String, &'static str> {
        self.0.ensure_active()?;
        let sent = with_images(messages, images)?;
        let reply = self.call(json!({"op":"complete","messages":sent}), options)?;
        reply["text"]
            .as_str()
            .map(String::from)
            .ok_or("missing completion text")
    }

    pub async fn acomplete(
        &self,
        messages: &[Value],
        images: &[Image<'_>],
        options: &Options<'_>,
    ) -> Result<String, &'static str> {
        self.complete(messages, images, options)
    }

    pub fn structured(
        &self,
        instructions: &str,
        inputs: &[Input<'_>],
        schema: Option<&Value>,
        system: Option<&str>,
        options: &Options<'_>,
    ) -> Result<Completion, &'static str> {
        self.0.ensure_active()?;
        if schema.is_some_and(|s| !s.is_object()) {
            return Err("expected schema object");
        }
        let args = json!({
            "op":"complete_structured", "instructions":instructions,
            "input":blocks(inputs), "json_schema":schema, "json_mode":schema.is_none(),
            "system_prompt":system,
        });
        let reply = self.call(args, options)?;
        let field = |k: &str| {
            reply[k]
                .as_str()
                .map(String::from)
                .ok_or("invalid completion")
        };
        // Public host counters have short keys to avoid passing credential-like fields.
        Ok(Completion {
            text: field("text")?,
            model: field("model")?,
            parsed: reply["parsed"].clone(),
            provider: field("provider")?,
            input_tokens: reply["usage"]["input"].as_u64().unwrap_or_default(),
            output_tokens: reply["usage"]["output"].as_u64().unwrap_or_default(),
        })
    }

    pub async fn astructured(
        &self,
        instructions: &str,
        inputs: &[Input<'_>],
        schema: Option<&Value>,
        system: Option<&str>,
        options: &Options<'_>,
    ) -> Result<Completion, &'static str> {
        self.structured(instructions, inputs, schema, system, options)
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
    }
}

crate::native::inputs::assign! {
    Message {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_user ["role"] eq => "user",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_user_only() {
        let sent = [
            json!({"role":"user","content":"look"}),
            json!({"role":"assistant","content":"ok"}),
        ];
        let image = Image {
            mime: "image/png",
            data: &[255],
        };
        let out = with_images(&sent, &[image]).unwrap();
        assert_eq!(out[0]["content"][0]["text"], "look");
        assert_eq!(
            out[0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,/w=="
        );
        assert_eq!(out[1], sent[1]);
        assert_eq!(sent[0]["content"], "look");
        assert_eq!(with_images(&[], &[image]).unwrap()[0]["role"], "user");
    }
}
