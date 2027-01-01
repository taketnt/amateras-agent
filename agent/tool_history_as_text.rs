use serde_json::{json, Value};
use std::borrow::Cow;
fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(a) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => s.as_str(),
                Value::Object(_) if v["type"].is_null() || v["type"] == "text" => {
                    v["text"].as_str().unwrap_or_default()
                }
                _ => "[non-text content]",
            })
            .collect::<Vec<_>>()
            .join("\n"),
        v => v.to_string(),
    }
}
pub fn tool_history_for_request<'a>(
    messages: &'a [Value],
    tools: &[Value],
    choice: Option<&str>,
) -> Cow<'a, [Value]> {
    let calls = |m: &Value| m["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
    if (!tools.is_empty() && choice != Some("none"))
        || !messages.iter().any(|m| m["role"] == "tool" || calls(m))
    {
        return Cow::Borrowed(messages);
    }
    Cow::Owned(messages.iter().map(|m|{
if m["role"]=="tool"{
return json!({"role":"assistant","content":format!("[Tool result {}]: {}",m["tool_call_id"].as_str().unwrap_or_default(),text_of(&m["content"]))})
}
let mut row=m.clone();
if m["role"]=="assistant"&&calls(m){
let mut text=text_of(&m["content"]);if !text.is_empty(){text.push('\n')}
text.push_str("[Tool calls:\n");
for call in m["tool_calls"].as_array().unwrap().iter().filter(|c|c.is_object()){
let f=&call["function"];text.push_str(&format!("  {}({})\n",f["name"].as_str().filter(|v|!v.is_empty()).unwrap_or("tool"),text_of(&f["arguments"])));
}
text.push(']');row.as_object_mut().unwrap().remove("tool_calls");row["content"]=text.into();
}row
}).collect())
}

crate::native::inputs::fields! {
    Msg {
        content,
        role,
        tool_call_id || "",
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text || "",
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Msg {
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tc {
        function || {},
    }
}

crate::native::inputs::assign! {
    Rewritten {
        set_content ["content"],
    }
}
