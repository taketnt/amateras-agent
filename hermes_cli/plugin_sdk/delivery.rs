//! Ordered hook delivery. Policy decisions see the exact validated argument snapshot.
use super::services::Services;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Legacy,
    Edit,
    Observe,
    Decide,
}

pub struct SdkCallback<'a> {
    pub owner: &'a str,
    pub phase: Phase,
    pub hold_stream: bool,
    pub services: Services<'a>,
}

pub trait DeliveryHost {
    /// Authorize this event, build the declared snapshot and invoke the registered callback.
    fn invoke(
        &mut self,
        callback: &SdkCallback<'_>,
        name: &str,
        payload: &Value,
        session: &str,
    ) -> Result<Value, &'static str>;
    fn coerce(&self, tool: &str, args: &Value) -> Result<Value, &'static str>;
    fn validate(&self, tool: &str, args: &Value) -> Result<(), &'static str>;
    fn event_delivered(&mut self) {}
}

#[derive(Debug)]
pub struct Delivery {
    pub payload: Value,
    pub results: Vec<Value>,
    pub withheld: bool,
}

fn transform(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "transform_llm_output" => Some(("response_text", "This reply")),
        "transform_tool_result" => Some(("result", "The tool ran, but its result")),
        "transform_terminal_output" => Some(("output", "The output of this command")),
        _ => None,
    }
}

fn apply_edit(payload: &mut Value, answer: &Value) -> Result<(), &'static str> {
    let changes = answer["args"].as_object().ok_or("invalid edit")?;
    let args = payload["args"].as_object_mut().ok_or("invalid tool args")?;
    args.extend(changes.clone());
    Ok(())
}

impl Delivery {
    pub fn blocked(&self) -> bool {
        self.results.iter().any(|v| v["action"] == "block")
    }

    fn refuse(&mut self, name: &str, owner: &str, message: &str) {
        if let Some((field, subject)) = transform(name) {
            let notice =
                format!("{subject} was withheld because plugin '{owner}' could not inspect it");
            let notice = if field == "result" {
                json!({"error":notice}).to_string()
            } else {
                notice
            };
            self.payload[field] = json!(notice);
            self.results = vec![json!(notice)];
            self.withheld = true;
        } else {
            self.results
                .push(json!({"action":"block","message":message}));
        }
    }

    fn typed(&mut self, host: &dyn DeliveryHost) -> Result<(), &'static str> {
        let name = self.payload["tool_name"].as_str().ok_or("missing tool")?;
        let args = host.coerce(name, &self.payload["args"])?;
        if !args.is_object() {
            return Err("invalid arguments");
        }
        self.payload["args"] = args;
        Ok(())
    }

    pub fn run(
        name: &str,
        callbacks: &[SdkCallback<'_>],
        payload: &Value,
        held: bool,
        host: &mut dyn DeliveryHost,
    ) -> Result<Self, &'static str> {
        if !payload.is_object() {
            return Err("invalid event payload");
        }
        let mut delivery = Self {
            payload: payload.clone(),
            results: Vec::new(),
            withheld: false,
        };
        let tool = name == "pre_tool_call";
        let field = transform(name)
            .filter(|_| !held || callbacks.iter().any(|c| c.hold_stream))
            .map(|(key, _)| key);
        let mut order: Vec<_> = callbacks.iter().collect();
        if tool {
            order.sort_by_key(|c| match c.phase {
                Phase::Edit => 0,
                Phase::Legacy => 1,
                Phase::Observe => 2,
                Phase::Decide => 3,
            });
        } else if field.is_some() {
            order.sort_by_key(|c| c.phase != Phase::Legacy);
        }
        let mut validated = false;
        let mut legacy_output = false;
        let mut edited = false;
        for callback in order {
            if delivery.blocked() || delivery.withheld {
                break;
            }
            if tool && callback.phase != Phase::Legacy && !validated {
                delivery.typed(host)?;
                if callback.phase == Phase::Decide && !validated {
                    delivery.validate(host)?;
                    validated = true;
                }
            }
            let session = payload["session_id"].as_str().unwrap_or_default();
            let answer = callback
                .services
                .ensure_active()
                .and_then(|_| host.invoke(callback, name, &delivery.payload, session))
                .and_then(|v| {
                    callback.services.ensure_active()?;
                    if v.get("uninspectable").is_some() {
                        Err("uninspectable event")
                    } else {
                        Ok(v)
                    }
                });
            let Ok(answer) = answer else {
                delivery.refuse(name, callback.owner, "Plugin could not inspect the event");
                break;
            };
            host.event_delivered();
            if answer.is_null() {
                continue;
            }
            if let Some(key) = field {
                let usable = answer
                    .as_str()
                    .is_some_and(|s| !s.is_empty() || key != "response_text");
                if callback.phase == Phase::Legacy {
                    if usable && !legacy_output {
                        delivery.payload[key] = answer.clone();
                        legacy_output = true;
                    }
                    delivery.results.push(answer);
                } else if usable {
                    delivery.payload[key] = answer.clone();
                    delivery.results = vec![answer];
                }
                continue;
            }
            if tool && answer["action"] == "modify" {
                if !matches!(callback.phase, Phase::Edit | Phase::Legacy) {
                    return Err("tool arguments cannot change after review");
                }
                apply_edit(&mut delivery.payload, &answer)?;
                edited = true;
            } else {
                delivery.results.push(answer);
            }
        }
        if tool && !delivery.blocked() && (edited || validated) {
            if !validated {
                delivery.typed(host)?;
                delivery.validate(host)?;
            }
            if edited || delivery.payload["args"] != payload["args"] {
                delivery.results.push(json!({
                    "action": "modify",
                    "args": delivery.payload["args"]
                }));
            }
        }
        Ok(delivery)
    }

    fn validate(&self, host: &dyn DeliveryHost) -> Result<(), &'static str> {
        let name = self.payload["tool_name"].as_str().ok_or("missing tool")?;
        host.validate(name, &self.payload["args"])
    }
}

crate::native::failure::named! {
    UninspectableEvent: ["ValueError", "Exception"],
}

pub fn matches_priced(value: &str) -> bool {
    matches!(value, "post_api_request" | "post_auxiliary_call")
}

crate::native::inputs::fields! {
    Kwargs {
        session_id || "",
    }
    Payload {
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        action,
        args,
    }
}

crate::native::inputs::required! {
    Answer {
        args,
        uninspectable,
    }
    Payload {
        args,
        tool_name,
    }
    Shared {
        args,
    }
    Typed {
        args,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Answer {
        uninspectable ["uninspectable"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Shared {
        args,
    }
}

crate::native::inputs::checks! {
    Answer {
        action_is_modify ["action"] eq => "modify",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifications_are_detached_and_withholding_replaces_output() {
        let original = json!({"args":{"a":1,"b":2}});
        let mut copy = original.clone();
        apply_edit(&mut copy, &json!({"args":{"b":3}})).unwrap();
        assert_eq!(copy["args"], json!({"a":1,"b":3}));
        assert_eq!(original["args"]["b"], 2);
        let mut d = Delivery {
            payload: json!({"result":"private"}),
            results: vec![json!("private")],
            withheld: false,
        };
        d.refuse("transform_tool_result", "filter", "inspection failed");
        assert!(d.withheld);
        assert_eq!(d.results, vec![d.payload["result"].clone()]);
        assert!(!d.payload.to_string().contains("private"));
    }
}
