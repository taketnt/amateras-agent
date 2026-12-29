use serde_json::Value;

pub fn is_machinery(row: &Value) -> bool {
    row["display_kind"]
        .as_str()
        .is_some_and(|kind| MACHINERY_DISPLAY_KINDS.contains(&kind))
}

pub const INTERNAL_NOTIFICATION_DISPLAY_KIND: &str = "internal_notification";
pub const PRODUCER_NOTICE_DISPLAY_KINDS: [&str; 2] =
    ["process_complete", "async_delegation_complete"];
pub const MACHINERY_DISPLAY_KINDS: [&str; 3] = [
    INTERNAL_NOTIFICATION_DISPLAY_KIND,
    PRODUCER_NOTICE_DISPLAY_KINDS[0],
    PRODUCER_NOTICE_DISPLAY_KINDS[1],
];
pub const PRESENTATION_KEY: &str = "presentation";
pub const NOTICE_PRESENTATION: &str = "notice";
pub const USER_PRESENTATION: &str = "user";
pub const NOTICE_PRODUCERS: [&str; 8] = [
    "completion",
    "watch_match",
    "watch_disabled",
    "heartbeat",
    "async_delegation",
    "hook_wake",
    "kanban-wake",
    "cron",
];

pub fn identity_producer(identity: &str) -> Option<String> {
    if !identity.starts_with('[') {
        return None;
    }
    let parts: Vec<Value> = serde_json::from_str(identity).ok()?;
    Some(parts.first()?.as_str()?.to_owned())
}
pub fn notice_presentation(metadata: Option<&Value>) -> Value {
    let mut data = metadata
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    data.insert(PRESENTATION_KEY.into(), NOTICE_PRESENTATION.into());
    Value::Object(data)
}
pub fn declare_user_presentation(display_kind: Option<&str>, metadata: &Value) -> Value {
    let mut result = metadata.clone();
    if display_kind.is_none_or(str::is_empty)
        && (metadata.is_object() || metadata.is_null())
        && !matches!(
            metadata[PRESENTATION_KEY].as_str(),
            Some(NOTICE_PRESENTATION | USER_PRESENTATION)
        )
    {
        result[PRESENTATION_KEY] = USER_PRESENTATION.into();
    }
    result
}
