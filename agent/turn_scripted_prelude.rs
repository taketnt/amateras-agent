//! Scripted tool calls are proposals. The host's normal policy and tool round apply.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn sorted_json(value: &Value) -> String {
    match value {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(sorted_json).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort();
            let entries = keys.into_iter().map(|k| {
                format!(
                    "{}: {}",
                    sorted_json(&json!(k)),
                    sorted_json(&m[k.as_str()])
                )
            });
            format!("{{{}}}", entries.collect::<Vec<_>>().join(", "))
        }
        Value::String(s) => {
            let mut result = String::new();
            for unit in json!(s).to_string().encode_utf16() {
                if unit >= 127 {
                    result.push_str(&format!("\\u{unit:04x}"));
                } else {
                    result.push(unit as u8 as char);
                }
            }
            result
        }
        _ => value.to_string(),
    }
}
pub fn prelude_call_id(session: &str, name: &str, args: &Value, index: usize) -> String {
    let seed = format!("{name}:{session}:{}:{index}", sorted_json(args));
    let hash = format!("{:x}", Sha256::digest(seed.as_bytes()));
    format!("call_{}", &hash[..12])
}
pub trait Prelude {
    fn next_call(&mut self, result: Option<&Value>) -> Option<(String, String, Value)>;
    fn close(&mut self);
}
pub trait ToolRound {
    fn interrupted(&self) -> bool;
    fn session(&self) -> &str;
    fn messages(&self) -> &[Value];
    fn run_authorized_round(&mut self, assistant: Value) -> Result<Value, String>;
}
struct Guard<'a>(&'a mut dyn Prelude);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}
pub fn run_scripted_prelude(
    host: &mut impl ToolRound,
    script: &mut dyn Prelude,
) -> Result<Option<Value>, String> {
    let guard = Guard(script);
    let mut previous = None;
    let mut verdict = None;
    while !host.interrupted() {
        let Some((content, name, args)) = guard.0.next_call(previous.as_ref()) else {
            break;
        };
        let id = prelude_call_id(host.session(), &name, &args, host.messages().len());
        let proposal = json!({"role":"assistant","content":content,"finish_reason":"tool_calls",
            "tool_calls":[{"type":"function","id":id,"function":{"name":name,"arguments":args.to_string()}}]});
        let next = host.run_authorized_round(proposal)?;
        let more = next["action"] == "continue";
        verdict = Some(next);
        if !more {
            break;
        }
        previous = host
            .messages()
            .last()
            .filter(|m| m["role"] == "tool")
            .and_then(|m| m.get("content"))
            .cloned();
    }
    Ok(verdict)
}
pub fn play_prelude(
    host: &mut impl ToolRound,
    script: Option<&mut dyn Prelude>,
) -> Result<(String, Value), String> {
    if let Some(script) = script {
        if let Some(verdict) = run_scripted_prelude(host, script)? {
            if let Some(action @ ("return" | "break")) = verdict["action"].as_str() {
                return Ok((action.into(), verdict["result"].clone()));
            }
        }
    }
    Ok(("run".into(), Value::Null))
}

#[test]
fn prelude_id_uses_sorted_ascii_escaped_arguments() {
    assert_eq!(
        prelude_call_id("s", "lookup", &json!({"z":1,"a":"雪"}), 2),
        "call_1ec4d6901033"
    );
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tail {
        content,
        role,
    }
}
