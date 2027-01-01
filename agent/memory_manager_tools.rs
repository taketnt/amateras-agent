use serde_json::{json, Value};
use std::collections::BTreeSet;
pub fn normalize_tool_schema(schema: &Value) -> Option<&Value> {
    let spec = if schema["type"] == "function" && schema["function"].is_object() {
        &schema["function"]
    } else {
        schema
    };
    spec["name"]
        .as_str()
        .filter(|n| !n.is_empty() && !n.chars().any(|c| c.is_whitespace() || c.is_control()))?;
    Some(spec)
}
pub fn memory_provider_tools_enabled(
    enabled: Option<&[String]>,
    disabled: &[String],
    present: bool,
    includes_memory: impl Fn(&str) -> bool,
) -> bool {
    if disabled
        .iter()
        .any(|s| matches!(s.as_str(), "memory" | "all" | "*"))
    {
        return false;
    }
    present || enabled.is_none_or(|list| list.iter().any(|s| s == "memory" || includes_memory(s)))
}
#[derive(Default)]
pub struct RegistryReservations {
    pub registered: BTreeSet<String>,
    pub owned: BTreeSet<String>,
    pub selected: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
    pub all_disabled: bool,
}
impl RegistryReservations {
    pub fn reserved(&self, name: &str) -> bool {
        self.registered.contains(name)
            && !self.owned.contains(name)
            && (self.all_disabled || self.selected.contains(name) || self.disabled.contains(name))
    }
}
pub fn inject_memory_provider_tools(
    tools: &mut Vec<Value>,
    schemas: &[Value],
    valid: &mut BTreeSet<String>,
    registry: &RegistryReservations,
    exposed: bool,
) -> BTreeSet<String> {
    let mut claimed = BTreeSet::new();
    if !exposed || registry.all_disabled {
        return claimed;
    }
    let mut seen: BTreeSet<String> = tools
        .iter()
        .filter_map(normalize_tool_schema)
        .filter_map(|s| s["name"].as_str().map(str::to_owned))
        .collect();
    for schema in schemas.iter().filter_map(normalize_tool_schema) {
        let Some(name) = schema["name"].as_str() else {
            continue;
        };
        if registry.reserved(name) || !seen.insert(name.into()) {
            continue;
        }
        tools.push(json!({"type":"function","function":schema}));
        valid.insert(name.into());
        claimed.insert(name.into());
    }
    claimed
}

crate::native::inputs::fields! {
    @module result_inputs;
    Tool {
        function => {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        function,
        name => "",
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Schema {
        function,
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    EnabledToolsets {
        memory ["memory"],
    }
}

crate::native::inputs::checks! {
    Schema {
        type_is_function ["type"] eq => "function",
    }
}
