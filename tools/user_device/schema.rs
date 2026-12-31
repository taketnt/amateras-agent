use super::{
    descriptor::{clean, device_tool_names, os_name, DEVICE_TOOL_NAMES},
    machines::Machine,
};
use serde_json::{json, Value};
pub fn device_property(descriptor: &Value, machines: &[Machine], agent_side: bool) -> Value {
    let mut names = vec!["agent"];
    let mut parts = vec![if agent_side {
        "Which computer to act on. \"agent\" (default): the machine you run on.".to_owned()
    } else {
        "Which computer to act on. \"agent\" (default) has no computer-use driver here.".to_owned()
    }];
    if descriptor.as_object().is_some_and(|m| !m.is_empty()) {
        names.push("user");
        let os = clean(os_name(descriptor["os"].as_str().unwrap_or("")), 128);
        parts.push(format!(
            "\"user\": the user's own computer ({os}, via the Amateras Desktop app)."
        ));
    }
    for m in machines {
        names.push(&m.id);
        parts.push(format!("\"{}\": {} (SSH).", m.id, m.label));
    }
    json!({"type":"string","enum":names,"description":parts.join(" ")})
}
fn with_device(tool: &mut Value, prop: Option<&Value>) {
    if prop.is_none()
        && tool["function"]["parameters"]["properties"]
            .get("device")
            .is_none()
    {
        return;
    }
    if !tool["function"].is_object() {
        return;
    }
    for k in ["parameters", "properties"] {
        let field = if k == "parameters" {
            &mut tool["function"]["parameters"]
        } else {
            &mut tool["function"]["parameters"]["properties"]
        };
        if field.is_null() {
            *field = json!({});
        }
        if !field.is_object() {
            return;
        }
    }
    let Some(props) = tool["function"]["parameters"]["properties"].as_object_mut() else {
        return;
    };
    if let Some(p) = prop {
        props.insert("device".into(), p.clone());
    } else {
        props.remove("device");
    }
}
/// Only pass a computer-use schema if the host explicitly selected that tool.
pub fn apply_device_parameter(
    tools: &[Value],
    d: &Value,
    machines: &[Machine],
    selected: Option<&Value>,
) -> Vec<Value> {
    let names = device_tool_names(d);
    let base =
        (!names.is_empty() || !machines.is_empty()).then(|| device_property(d, machines, true));
    let cua = names
        .contains(&"computer_use")
        .then(|| device_property(d, &[], true));
    let device_only = device_property(d, &[], false);
    let mut out = tools.to_vec();
    if cua.is_some() && !out.iter().any(|v| v["function"]["name"] == "computer_use") {
        if let Some(schema) = selected.filter(|s| s["name"] == "computer_use") {
            let mut tool = json!({"type":"function","function":schema});
            with_device(&mut tool, Some(&device_only));
            out.push(tool);
        }
    }
    for tool in &mut out {
        match tool["function"]["name"].as_str() {
            Some("computer_use") => {
                if cua.is_none()
                    || tool["function"]["parameters"]["properties"]["device"] != device_only
                {
                    with_device(tool, cua.as_ref());
                }
            }
            Some(name) if DEVICE_TOOL_NAMES.contains(&name) => with_device(tool, base.as_ref()),
            _ => {}
        }
    }
    out
}
crate::native::inputs::fields! {
    Params {
        properties || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_routes_preserves_unrelated_tool_fields() {
        let tools = vec![
            json!({"function":{"name":"read_file","parameters":{"properties":{"path":{}}}}}),
            json!({"function":{"name":"custom","parameters":{"properties":{"device":{"type":"number"}}}}}),
        ];
        let active = apply_device_parameter(&tools, &json!({"device_id":"d"}), &[], None);
        assert_eq!(
            active[0]["function"]["parameters"]["properties"]["device"]["enum"],
            json!(["agent", "user"])
        );
        assert_eq!(
            apply_device_parameter(&active, &Value::Null, &[], None),
            tools
        );
    }
}
