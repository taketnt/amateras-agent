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

#[test]
fn clarify_forms_and_permission_choices() {
    for key in ["clientCapabilities", "capabilities"] {
        assert!(client_supports_form_elicitation(
            &json!({(key):{"elicitation":{"form":{}}}})
        ));
        assert!(!client_supports_form_elicitation(
            &json!({(key):{"elicitation":{"form":null}}})
        ));
    }
    let mut prompt = json!({"question":"Which?","prompt_id":"p"});
    assert_eq!(
        build_clarify_elicitation("s", &prompt).unwrap()["requestedSchema"]["properties"]["answer"],
        json!({"type":"string"})
    );
    prompt["choices"] = json!(["a", "茶"]);
    let single = build_clarify_elicitation("s", &prompt).unwrap();
    assert_eq!(
        single["requestedSchema"]["properties"]["answer"],
        json!({"type":"string","enum":["a","茶"]})
    );
    prompt["multi_select"] = json!(true);
    assert_eq!(
        build_clarify_elicitation("s", &prompt).unwrap()["requestedSchema"]["properties"]["answer"],
        json!({"type":"array","items":{"type":"string","enum":["a","茶"]}})
    );
    let (call, options, answers) = build_clarify_permission(&prompt).unwrap();
    assert_eq!(call["toolCallId"], "clarify-p");
    assert_eq!(call["rawInput"]["choices"], prompt["choices"]);
    assert_eq!(
        options[2],
        json!({"optionId":"skip","kind":"reject_once","name":"Skip"})
    );
    assert_eq!(answers["choice-1"], "茶");
    assert_eq!(answers["skip"], "");
    for action in ["decline", "cancel"] {
        assert_eq!(
            elicited_answer(&json!({"action":action})).as_deref(),
            Some("")
        );
    }
    assert_eq!(
        elicited_answer(&json!({"action":"accept","content":{"answer":["a","茶"]}})).as_deref(),
        Some(r#"["a", "茶"]"#)
    );
    assert_eq!(
        elicited_answer(&json!({"action":"accept","content":{"answer":"text"}})).as_deref(),
        Some("text")
    );
    assert_eq!(
        elicited_answer(&json!({"action":"accept","content":{"answer":[1]}})),
        None
    );
    assert_eq!(elicited_answer(&json!({"action":"other"})), None);
}
