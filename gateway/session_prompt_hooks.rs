//! Observer callbacks execute in order on an owner-scoped worker.
use serde_json::{json, Value};
use std::{collections::HashMap, sync::mpsc, thread};
pub const OPENED: &str = "on_session_prompt";
pub const SETTLED: &str = "on_session_prompt_settled";
pub const PERSON_METHODS: &[&str] = &[
    "sudo",
    "secret",
    "clarify",
    "vault.unlock_prompt",
    "vault.code",
    "vault.save_login",
];
pub struct Opened(Value);
pub struct PromptTable {
    observed: HashMap<String, Opened>,
    queue: mpsc::Sender<(&'static str, Value)>,
}
fn redact(value: &mut Value, scrub: &impl Fn(&str) -> Option<String>) {
    match value {
        Value::String(s) => *s = scrub(s).unwrap_or_default(),
        Value::Array(a) => a.iter_mut().for_each(|v| redact(v, scrub)),
        Value::Object(o) => o.values_mut().for_each(|v| redact(v, scrub)),
        _ => {}
    }
}
impl PromptTable {
    pub fn new(
        scrub: impl Fn(&str) -> Option<String> + Send + 'static,
        dispatch: impl Fn(&str, Value) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (queue, rx) = mpsc::channel::<(&'static str, Value)>();
        thread::Builder::new()
            .name("session-prompt-hooks".into())
            .spawn(move || {
                for (name, mut payload) in rx {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if let Some(params) = payload.get_mut("params") {
                            redact(params, &scrub)
                        }
                        dispatch(name, payload)
                    }));
                }
            })?;
        Ok(Self {
            observed: HashMap::new(),
            queue,
        })
    }
    fn open(
        &self,
        session: &str,
        id: &str,
        kind: &str,
        generation: &Value,
        params: &Value,
    ) -> Opened {
        let row = json!({"session_id":session,"kind":kind,"prompt_id":id,"execution_generation":generation});
        let mut payload = row.clone();
        payload["params"] = params.clone();
        let _ = self.queue.send((OPENED, payload));
        Opened(row)
    }
    pub fn control_opened(&mut self, session: &str, id: &str, held: Option<&Value>) {
        let Some(prompt) = held else { return };
        if self.observed.contains_key(id) {
            return;
        }
        let Some(kind) = prompt["kind"].as_str() else {
            return;
        };
        let opened = self.open(session, id, kind, &prompt["execution_generation"], prompt);
        self.observed.insert(id.into(), opened);
    }
    pub fn pop(&mut self, id: &str) {
        let opened = self.observed.remove(id);
        self.request_settled(opened, "settled")
    }
    pub fn request_opened(
        &self,
        session: &str,
        id: &str,
        method: &str,
        params: &Value,
        replay: bool,
    ) -> Option<Opened> {
        (replay && PERSON_METHODS.contains(&method))
            .then(|| self.open(session, id, method, &Value::Null, params))
    }
    pub fn request_settled(&self, opened: Option<Opened>, reason: &str) {
        if let Some(Opened(mut payload)) = opened {
            payload["reason"] = json!(reason);
            let _ = self.queue.send((SETTLED, payload));
        }
    }
}

crate::native::inputs::required! {
    Payload {
        params,
    }
    Prompt {
        kind,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        params ["params"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prompt {
        execution_generation,
    }
}
