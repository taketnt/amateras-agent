//! Host-driven MCP tool registry. No stdio service, credentials or listeners
//! are created. A host supplies only its configured and enabled definitions.
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub const AMATERAS_TOOLS_MCP_SERVER_NAME: &str = "amateras-tools";
pub const EXPOSED_TOOLS: &[&str] = &[
    "web_search",
    "web_extract",
    "vision_analyze",
    "image_generate",
    "skill_view",
    "skills_list",
    "text_to_speech",
    "kanban_complete",
    "kanban_block",
    "kanban_schedule",
    "kanban_request_review",
    "kanban_request_changes",
    "kanban_comment",
    "kanban_heartbeat",
    "kanban_show",
    "kanban_list",
    "kanban_create",
    "kanban_unblock",
    "kanban_link",
];

pub fn signature_from_schema(schema: &Value) -> Option<Value> {
    let mut schema = if schema.is_null() {
        json!({"type":"object","properties":{}})
    } else {
        schema.clone()
    };
    if !schema.is_object() || schema.get("type").is_some_and(|v| v != "object") {
        return None;
    }
    schema["type"] = json!("object");
    if schema.get("properties").is_none() {
        schema["properties"] = json!({})
    }
    schema["properties"]
        .as_object_mut()?
        .retain(|k, v| !k.starts_with('_') && !k.is_empty() && v.is_object());
    if let Some(required) = schema.get("required") {
        for name in required.as_array()? {
            schema["properties"].get(name.as_str()?)?;
        }
    }
    Some(schema)
}
pub struct ToolSurface {
    generation: u64,
    tools: BTreeMap<String, Value>,
}
impl ToolSurface {
    pub fn build_server(
        generation: u64,
        definitions: &[Value],
        enabled: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        if generation == 0 {
            return Err("Missing tool generation".into());
        }
        let mut tools = BTreeMap::new();
        for definition in definitions {
            if definition["type"] != "function" {
                continue;
            }
            let f = &definition["function"];
            let Some(name) = f["name"]
                .as_str()
                .filter(|n| EXPOSED_TOOLS.contains(n) && enabled(n))
            else {
                continue;
            };
            let Some(schema) = signature_from_schema(&f["parameters"]) else {
                continue;
            };
            let spec = json!({"name":name,"description":f["description"].as_str().unwrap_or(name),"inputSchema":schema});
            if tools.insert(name.into(), spec).is_some() {
                return Err("Ambiguous tool name".into());
            }
        }
        Ok(Self { generation, tools })
    }
    pub fn list_tools(&self) -> Value {
        json!({"tools":self.tools.values().collect::<Vec<_>>()})
    }
    pub fn call_tool(
        &self,
        generation: u64,
        name: &str,
        arguments: &Value,
        approve: impl FnOnce(&str, &Value) -> bool,
        dispatch: impl FnOnce(&str, &Value) -> Result<Value, String>,
    ) -> Result<Value, String> {
        if generation != self.generation {
            return Err("Stale tool generation".into());
        }
        let spec = self.tools.get(name).ok_or("Unknown or disabled tool")?;
        let schema = &spec["inputSchema"];
        let mut args = arguments
            .as_object()
            .cloned()
            .ok_or("Expected an argument object")?;
        args.retain(|_, v| !v.is_null());
        for k in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !args.contains_key(k) {
                return Err("Missing required argument".into());
            }
        }
        for (k, v) in &args {
            let prop = schema["properties"].get(k).ok_or("Unknown argument")?;
            let valid = match prop["type"].as_str() {
                Some("string") => v.is_string(),
                Some("integer") => v.is_i64() || v.is_u64(),
                Some("number") => v.is_number(),
                Some("boolean") => v.is_boolean(),
                Some("array") => v.is_array(),
                Some("object") => v.is_object(),
                None => prop.get("type").is_none(),
                _ => false,
            };
            if !valid || prop["enum"].as_array().is_some_and(|a| !a.contains(v)) {
                return Err("Invalid argument".into());
            }
        }
        let args = Value::Object(args);
        if !approve(name, &args) {
            return Err("Tool call declined".into());
        }
        dispatch(name, &args)
    }
}
