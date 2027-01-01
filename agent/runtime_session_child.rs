//! The local owner provisions the child and holds reservation keys privately.
use super::runtime_session_store::{LocalOwner, RuntimeSessionStore, WorkerResult};
use serde_json::{json, Value};
pub trait ChildOwner: LocalOwner {
    type Child: LocalOwner;
    /// Mint a single-use local capability, bound to the parent assignment.
    fn reserve_capability(&mut self) -> WorkerResult<String>;
    fn open_child(&mut self, scope: &Value, directory: &str) -> WorkerResult<Self::Child>;
}
pub struct ChildSessionStore<H: LocalOwner> {
    store: RuntimeSessionStore<H>,
    finished: bool,
}
impl<H: LocalOwner> ChildSessionStore<H> {
    pub fn reserved_session_id(&self) -> &str {
        self.store.session_id()
    }
    pub fn create_session(&mut self, sid: &str, fields: &Value) -> WorkerResult<Value> {
        let mut config = Value::Null;
        for key in ["max_iterations", "max_tokens", "reasoning_config"] {
            if let Some(v) = fields["model_config"].get(key) {
                config[key] = v.clone()
            }
        }
        self.store.create_session(sid,"subagent",&json!({"model":fields["model"],"model_config":config,"system_prompt":fields["system_prompt"]}))
    }
    pub fn append_messages_batch(
        &mut self,
        sid: &str,
        messages: &mut [Value],
        holder: Option<&str>,
    ) -> WorkerResult<u64> {
        self.store.append_messages_batch(sid, messages, holder)
    }
    pub fn retry_pending(&mut self) -> WorkerResult<Option<Value>> {
        self.store.retry_pending()
    }
    pub fn close(&mut self) -> WorkerResult<()> {
        if self.finished {
            return Ok(());
        }
        let result = if self.store.has_pending() {
            Err("pending_receipt")
        } else {
            self.store.finish().map(|_| ())
        };
        self.store.close();
        self.finished = true;
        result
    }
}
pub fn reserve_child_store<H: ChildOwner>(
    parent: &mut RuntimeSessionStore<H>,
) -> WorkerResult<ChildSessionStore<H::Child>> {
    parent.check(parent.session_id())?;
    if parent.has_pending() {
        return Err("pending_receipt");
    }
    let capability = parent.host.reserve_capability()?;
    if capability.len() < 32 {
        return Err("invalid_capability");
    }
    let reply = parent.apply("child.reserve", json!({"secret":capability}))?;
    if let Some(reason) = reply["refused"].as_str() {
        return Err(match reason {
            "delegation_capacity" => "delegation_capacity",
            "delegation_depth_exceeded" => "delegation_depth_exceeded",
            _ => "delegation_refused",
        });
    }
    let child = &reply["child"];
    let suffix = child["execution_id"]
        .as_str()
        .and_then(|s| s.rsplit_once(':'))
        .map(|(_, s)| s)
        .filter(|s| {
            !s.is_empty()
                && s.len() < 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .ok_or("invalid_execution_id")?;
    if child["session_id"] == parent.session_id()
        || child["execution_id"] == parent.scope()["execution_id"]
    {
        return Err("invalid_child");
    }
    let mut scope = parent.scope().clone();
    for k in ["session_id", "execution_id", "generation"] {
        scope[k] = child[k].clone()
    }
    scope["secret"] = Value::String(capability);
    let flags = json!({"turn_clock":parent.owner_takes_turn_clock(),"compaction_prompt":parent.owner_takes_compaction_prompt(),
        "dispatch_receipts":parent.supports("dispatch_receipts")});
    let host = parent.host.open_child(&scope, &format!("child-{suffix}"))?;
    Ok(ChildSessionStore {
        store: RuntimeSessionStore::open(host, scope, &flags)?,
        finished: false,
    })
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        model,
        model_config || {},
        system_prompt,
    }
}

crate::native::inputs::required! {
    Child {
        execution_id,
    }
    Result {
        child,
        refused,
    }
    Scope {
        session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        refused ["refused"],
    }
}
