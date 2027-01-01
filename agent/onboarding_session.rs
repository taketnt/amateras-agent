use super::onboarding_text::{greeting, turn_note};
use crate::session_rules::onboarding_flow::is_active;
use serde_json::{json, Value};

pub fn builds_onboarding(valid: &[String]) -> bool {
    valid.iter().any(|s| s == "setup_beat")
}
pub fn keeps_toolsets(enabled: Option<&[String]>) -> bool {
    enabled.is_some_and(|v| v.is_empty() || v.iter().any(|s| s == "onboarding"))
}
pub fn with_onboarding(
    enabled: Option<&[String]>,
    unrestricted_non_session: &[String],
) -> Vec<String> {
    let mut out = enabled.unwrap_or(unrestricted_non_session).to_vec();
    if !out.iter().any(|s| s == "onboarding") {
        out.push("onboarding".into())
    }
    out
}
fn fold(enabled: Option<&[String]>, available: &[String], include: bool) -> Option<Vec<String>> {
    if !include || keeps_toolsets(enabled) {
        enabled.map(|s| s.to_vec())
    } else {
        Some(with_onboarding(enabled, available))
    }
}
pub fn onboarding_toolsets(
    enabled: Option<&[String]>,
    available: &[String],
    record: Option<&Value>,
) -> Option<Vec<String>> {
    fold(enabled, available, record.is_some_and(is_active))
}
pub fn onboarding_chat_toolsets(
    enabled: Option<&[String]>,
    available: &[String],
    tip_record: Option<&Value>,
) -> Option<Vec<String>> {
    fold(enabled, available, tip_record.is_some_and(Value::is_object))
}
pub fn carry_onboarding_toolset(
    enabled: Option<&[String]>,
    available: &[String],
    built: &[String],
) -> Option<Vec<String>> {
    fold(enabled, available, built.iter().any(|s| s == "onboarding"))
}
pub fn onboarding_prelude(
    valid: &[String],
    record: &Value,
    history: &[Value],
) -> Option<(&'static str, &'static str, Value)> {
    if !builds_onboarding(valid) || !is_active(record) || record["beats"]["name"] != "pending" {
        return None;
    }
    let hello = greeting(record["facts"]["locale"].as_str());
    let said = history
        .iter()
        .any(|m| m["role"] == "assistant" && m["content"] == hello);
    Some((
        if said { "" } else { hello },
        "setup_beat",
        json!({"beat":"name"}),
    ))
}
pub fn onboarding_turn_note(
    valid: &[String],
    record: &Value,
    history_empty: bool,
    card_waiting: bool,
) -> String {
    if history_empty || card_waiting || !builds_onboarding(valid) || !is_active(record) {
        return String::new();
    }
    turn_note(record)
}
pub fn append_turn_note(prior: &mut String, note: &str) {
    if note.is_empty() {
        return;
    }
    if !prior.is_empty() {
        prior.push_str("\n\n")
    }
    prior.push_str(note);
}
#[test]
fn disabled_chat_stays_disabled() {
    let record = json!({"phase":"onboarding","beats":{"name":"pending"}});
    assert_eq!(
        onboarding_toolsets(Some(&[]), &[], Some(&record)),
        Some(vec![])
    );
    assert_eq!(
        onboarding_toolsets(None, &[], Some(&record)).unwrap(),
        vec!["onboarding".to_owned()]
    );
    let tools = ["setup_beat".into()];
    let (hello, _, _) = onboarding_prelude(&tools, &record, &[]).unwrap();
    assert_eq!(
        onboarding_prelude(
            &tools,
            &record,
            &[json!({"role":"assistant","content":hello})]
        )
        .unwrap()
        .0,
        ""
    );
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        facts || {},
    }
}

crate::native::inputs::required! {
    Record {
        beats,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Enabled {
        onboarding ["onboarding"],
    }
}
