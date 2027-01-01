//! Explicit SDK tool schemas. Invocation is exclusively through the scoped registry.
use crate::tools::registry::{Owner, ToolEntry, ToolRegistry};
use serde_json::{json, Value};

pub struct ToolError {
    pub message: String,
    pub details: Value,
}
impl ToolError {
    pub fn new(message: &str, details: Value) -> Result<Self, &'static str> {
        if message.trim().is_empty()
            || !details.as_object().is_some_and(|m| {
                !m.contains_key("error") && m.values().all(|v| !v.is_object() && !v.is_array())
            })
        {
            return Err("invalid error details");
        }
        Ok(Self {
            message: message.into(),
            details,
        })
    }
    fn encode(self) -> String {
        let mut result = if self.details.is_object() {
            self.details
        } else {
            json!({})
        };
        result["error"] = json!(self.message);
        result.to_string()
    }
}
#[derive(Clone, Debug)]
pub struct ArgumentError {
    pub tool: String,
    pub problems: Vec<String>,
}
fn validate(schema: &Value, v: &mut Value, path: &str, depth: usize, problems: &mut Vec<String>) {
    if problems.len() >= 8 {
        return;
    }
    if depth > 64 {
        problems.push(format!("{path}: nesting exceeds 64"));
        return;
    }
    if schema["enum"]
        .as_array()
        .is_some_and(|values| !values.contains(v))
    {
        problems.push(format!("{path}: unsupported value"));
        return;
    }
    let ok = match schema["type"].as_str() {
        Some("object") => v.is_object(),
        Some("array") => v.is_array(),
        Some("string") => v.is_string(),
        Some("number") => v.is_number(),
        Some("boolean") => v.is_boolean(),
        Some("null") => v.is_null(),
        Some("integer") => {
            if v.is_f64() {
                if let Some(n) = v
                    .as_f64()
                    .filter(|n| n.fract() == 0. && n.abs() <= 9007199254740991.)
                {
                    *v = json!(n as i64);
                }
            }
            v.is_i64() || v.is_u64()
        }
        _ => false,
    };
    if !ok {
        problems.push(format!("{path}: invalid type"));
        return;
    }
    if let Some(n) = v.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|m| n < m)
            || schema["maximum"].as_f64().is_some_and(|m| n > m)
        {
            problems.push(format!("{path}: outside permitted range"));
            return;
        }
    }
    if let Some(fields) = v.as_object_mut() {
        for (name, def) in schema["properties"].as_object().into_iter().flatten() {
            if !fields.contains_key(name) {
                if let Some(default) = def.get("default") {
                    fields.insert(name.clone(), default.clone());
                }
            }
        }
        for name in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if problems.len() >= 8 {
                return;
            }
            if !fields.contains_key(name) {
                problems.push(format!("{path}.{name}: required"));
            }
        }
        for (key, value) in fields {
            if problems.len() >= 8 {
                return;
            }
            if let Some(def) = schema["properties"].get(key.as_str()) {
                validate(def, value, &format!("{path}.{key}"), depth + 1, problems);
            } else {
                problems.push(format!("{path}.{key}: unknown field"));
            }
        }
    }
    if let Some(items) = v.as_array_mut() {
        for (i, item) in items.iter_mut().enumerate() {
            if problems.len() >= 8 {
                return;
            }
            validate(
                &schema["items"],
                item,
                &format!("{path}.{i}"),
                depth + 1,
                problems,
            );
        }
    }
}
#[derive(Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub toolset: String,
    pub emoji: String,
    pub summary: String,
    pub requires_env: Vec<String>,
    pub default_platforms: Vec<String>,
}
impl Tool {
    pub fn schema(&self) -> Value {
        let mut params = self.parameters.clone();
        if let Some(obj) = params.as_object_mut() {
            obj.remove("title");
            obj.entry("required").or_insert(json!([]));
            if let Some(fields) = obj.get_mut("properties").and_then(Value::as_object_mut) {
                for def in fields.values_mut() {
                    if let Some(m) = def.as_object_mut() {
                        m.remove("title");
                    }
                }
            }
        }
        json!({"description":self.description,"parameters":params,"strict":true})
    }
    pub fn parse(&self, arguments: &Value) -> Result<Value, ArgumentError> {
        let mut problems = vec![];
        let mut values = arguments.clone();
        if !values.is_object() {
            problems.push("arguments: object required".into());
        } else if values.get("ctx").is_some() {
            problems.push("ctx: supplied by Amateras".into());
        } else {
            validate(&self.parameters, &mut values, "arguments", 0, &mut problems);
        }
        if problems.is_empty() {
            Ok(values)
        } else {
            Err(ArgumentError {
                tool: self.name.clone(),
                problems,
            })
        }
    }
    pub fn register(
        self,
        registry: &mut ToolRegistry,
        session: Option<&str>,
        plugin: &str,
        run: impl Fn(Value) -> Result<Value, ToolError> + Send + Sync + 'static,
    ) -> Result<(), &'static str> {
        if self.parameters["type"] != "object"
            || !self.parameters["properties"].is_object()
            || self.parameters["properties"].get("ctx").is_some()
            || plugin.trim().is_empty()
        {
            return Err("invalid tool declaration");
        }
        let spec = self.clone();
        let mut entry = ToolEntry::new(
            &self.name,
            &self.toolset,
            self.schema(),
            Owner::Plugin(plugin.into()),
            move |args| match spec.parse(args) {
                Ok(values) if &values != args => {
                    json!({"error":"normalize arguments with Tool::parse before approval"})
                        .to_string()
                }
                Ok(values) => match run(values) {
                    Ok(result) => result.to_string(),
                    Err(e) => e.encode(),
                },
                Err(e) => json!({"error":"invalid arguments","problems":e.problems}).to_string(),
            },
        );
        entry.emoji = self.emoji;
        entry.search_hint = self.summary;
        entry.default_platforms = self.default_platforms.into_iter().collect();
        entry.requires_env = self.requires_env.into_iter().collect();
        registry.register(session, entry, false)
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        properties => {},
    }
}

crate::native::inputs::required! {
    Error {
        input,
        loc,
        msg,
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Details {
        error ["error"],
    }
    Normalized {
        ctx ["ctx"],
    }
}

crate::native::inputs::edits! {
    Field {
        pop_title remove ["title"] => null,
    }
    Schema {
        pop_title remove ["title"] => null,
        setdefault_required insert ["required"] => [],
    }
}
