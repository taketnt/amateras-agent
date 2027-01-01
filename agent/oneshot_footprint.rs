use serde_json::Value;
/// Keep persistent-session definitions unchanged and strip live controls on a copy.
pub fn oneshot_tool_schemas(tools: &[Value]) -> Vec<Value> {
    let mut out = tools.to_vec();
    for tool in &mut out {
        if tool["function"]["name"] != "delegate_task" {
            continue;
        }
        let f = &mut tool["function"];
        if let Some(props) = f
            .pointer_mut("/parameters/properties")
            .and_then(Value::as_object_mut)
        {
            for k in ["action", "subagent_id", "message"] {
                props.remove(k);
            }
            if let Some(item) = props.get_mut("tasks").and_then(|t| t.get_mut("items")) {
                if let Some(obj) = item.get_mut("properties").and_then(Value::as_object_mut) {
                    obj.remove("group");
                }
                if let Some(required) = item.get_mut("required").and_then(Value::as_array_mut) {
                    required.retain(|k| k != "group");
                }
            }
            f["description"] = "Delegate tasks and wait for their results within this call.".into();
        }
    }
    out
}

crate::native::inputs::fields! {
    @module result_inputs;
    Tool {
        function || {},
    }
}

crate::native::inputs::required! {
    Tool {
        function,
    }
}
