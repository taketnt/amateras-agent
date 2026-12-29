use serde_json::{json, Value};
use std::collections::HashMap;

pub const ELICITATION_METHOD: &str = "elicitation/create";
pub const SKIP_OPTION: &str = "skip";
pub fn client_supports_form_elicitation(params: &Value) -> bool {
    ["clientCapabilities", "capabilities"]
        .iter()
        .any(|key| !params[*key]["elicitation"]["form"].is_null())
}
fn choices(prompt: &Value) -> Option<Vec<&str>> {
    match &prompt["choices"] {
        Value::Null => Some(vec![]),
        Value::Array(items) => items.iter().map(Value::as_str).collect(),
        _ => None,
    }
}
pub fn build_clarify_elicitation(session: &str, prompt: &Value) -> Option<Value> {
    let question = prompt["question"].as_str()?;
    let items = choices(prompt)?;
    let mut schema = json!({"type":"string"});
    if !items.is_empty() {
        schema["enum"] = json!(items);
        if prompt["multi_select"] == true {
            schema = json!({"type":"array","items":schema});
        }
    }
    Some(
        json!({"sessionId":session,"mode":"form","message":question,"requestedSchema":{
        "type":"object","properties":{"answer":schema},"required":["answer"]}}),
    )
}
pub fn elicited_answer(response: &Value) -> Option<String> {
    match response["action"].as_str()? {
        "decline" | "cancel" => Some(String::new()),
        "accept" => match &response["content"]["answer"] {
            Value::Array(items) if items.iter().all(Value::is_string) => Some(format!(
                "[{}]",
                items
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Value::String(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}
pub type ClarifyPermission = (Value, Vec<Value>, HashMap<String, String>);
pub fn build_clarify_permission(prompt: &Value) -> Option<ClarifyPermission> {
    let items = choices(prompt)?;
    let id = prompt["prompt_id"].as_str()?;
    let question = prompt["question"].as_str()?;
    let mut options = vec![];
    let mut answers = HashMap::new();
    for (index, choice) in items.iter().enumerate() {
        let option = format!("choice-{index}");
        options.push(json!({"optionId":option,"kind":"allow_once","name":choice}));
        answers.insert(option, choice.to_string());
    }
    options.push(json!({"optionId":SKIP_OPTION,"kind":"reject_once","name":"Skip"}));
    answers.insert(SKIP_OPTION.into(), String::new());
    let call = json!({"toolCallId":format!("clarify-{id}"),"title":question,"kind":"other",
        "status":"pending","content":[{"type":"content","content":{"type":"text","text":question}}],
        "rawInput":{"question":question,"choices":items}});
    Some((call, options, answers))
}
