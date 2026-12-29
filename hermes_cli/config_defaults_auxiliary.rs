use serde_json::{json, Map, Value};

/// Construct defaults only. This function never schedules model requests.
pub fn aux(timeout: Value, reasoning_effort: bool, extra: Map<String, Value>) -> Value {
    let mut block = json!({
        "provider":"auto", "model":"", "base_url":"", "api_key":"",
        "timeout":timeout, "extra_body":{}
    });
    if reasoning_effort {
        block["reasoning_effort"] = json!("");
    }
    for (key, value) in extra {
        block[key] = value;
    }
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_defaults_can_be_overridden() {
        let mut extra = Map::new();
        extra.insert("timeout".into(), json!(5));
        let block = aux(json!(30), false, extra);
        assert_eq!(block["timeout"], 5);
        assert!(block.get("reasoning_effort").is_none());
        assert_eq!(aux(json!(30), true, Map::new())["reasoning_effort"], "");
    }
}
