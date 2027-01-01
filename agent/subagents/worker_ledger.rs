use super::owner_identity::ExecutionOwner;
use crate::persistence::{
    authority::coordination::{DELEGATION_ROUTE_KEYS, DELEGATION_TASK_FIELDS},
    workers::delegations::{dispatch_units, SHARED_DISPATCH_KEYS},
};
use serde_json::{json, Value};

/// Store must compare the supplied owner and generation in the same transaction
/// as the operation. A failed apply is never transparently retried.
pub trait WorkerStore {
    fn scope(&self) -> (u32, ExecutionOwner);
    fn apply(
        &mut self,
        owner: &ExecutionOwner,
        operation: &str,
        payload: &Value,
    ) -> Result<Value, String>;
}
pub struct WorkerDelegationLedger<S> {
    store: S,
    owner: ExecutionOwner,
}
pub fn bind_worker_delegation_store<S: WorkerStore>(
    store: S,
    expected: &ExecutionOwner,
) -> Result<WorkerDelegationLedger<S>, String> {
    let (pid, owner) = store.scope();
    if pid != std::process::id() {
        return Err("permission_denied".into());
    }
    expected.verify(&owner)?;
    Ok(WorkerDelegationLedger { store, owner })
}
impl<S: WorkerStore> WorkerDelegationLedger<S> {
    fn apply(&mut self, op: &str, args: Value) -> Result<Value, String> {
        let (pid, current) = self.store.scope();
        if pid != std::process::id() {
            return Err("worker_delegation_ledger_unbound".into());
        }
        self.owner.verify(&current)?;
        let reply = self.store.apply(&self.owner, op, &args)?;
        if let Some(r) = reply.get("refused") {
            return Err(r.as_str().unwrap_or("permission_denied").into());
        }
        if op == "delegation.dispatch" && reply.is_object() {
            return Ok(reply);
        }
        reply
            .get("value")
            .cloned()
            .ok_or_else(|| "Missing ledger response".into())
    }
    pub fn dispatch(&mut self, record: &Value, siblings: &[Value]) -> Result<Value, String> {
        let route = |row: &Value, k: &str| row.get(k).cloned().unwrap_or_else(|| json!(""));
        if record["parent_session_id"] != self.owner.parent.as_str() {
            return Err("permission_denied".into());
        }
        let unit = |item: &Value| -> Result<Value, String> {
            if DELEGATION_ROUTE_KEYS
                .iter()
                .any(|&(k, _)| route(item, k) != route(record, k))
            {
                return Err("permission_denied".into());
            }
            if ["scope_id", "user_id", "user_name", "private_to"]
                .iter()
                .any(|&k| !item[k].is_null() && item[k] != "")
            {
                return Err("unsupported_producer".into());
            }
            let mut task = json!({});
            for &k in DELEGATION_TASK_FIELDS {
                if let Some(v) = item.get(k) {
                    task[k] = v.clone()
                }
            }
            Ok(json!({"delegation_id":item["delegation_id"],"task":task}))
        };
        let mut payload = unit(record)?;
        for &(key, _) in DELEGATION_ROUTE_KEYS {
            payload[key] = route(record, key)
        }
        payload["dispatched_at"] = record["dispatched_at"].clone();
        if !siblings.is_empty() {
            let mut units = vec![];
            for row in siblings {
                let mut item = unit(row)?;
                for &k in SHARED_DISPATCH_KEYS {
                    if item["task"][k] != payload["task"][k] {
                        return Err("invalid_params".into());
                    }
                    if let Some(task) = item["task"].as_object_mut() {
                        task.remove(k);
                    }
                }
                units.push(item)
            }
            payload["siblings"] = Value::Array(units)
        }
        dispatch_units(&payload).map_err(|_| "Invalid delegation units")?;
        self.apply("delegation.dispatch", payload)
    }
    pub fn complete(
        &mut self,
        event: &Value,
        result: &Value,
        delivery: &str,
    ) -> Result<Value, String> {
        let mut payload = json!({"event":event,"result":result});
        if delivery != "pending" {
            payload["delivery"] = json!(delivery)
        }
        self.apply("delegation.complete", payload)
    }
    pub fn child(&mut self, id: &str, entry: &Value) -> Result<Value, String> {
        self.apply(
            "delegation.child",
            json!({"delegation_id":id,"entry":entry}),
        )
    }
    pub fn read(&mut self, id: &str) -> Result<Value, String> {
        self.apply("delegation.read", json!({"delegation_id":id}))
    }
    pub fn unscheduled(&mut self, id: &str) -> Result<Value, String> {
        self.apply("delegation.unscheduled", json!({"delegation_id":id}))
    }
}
macro_rules! claim_operations{
    ($($name:ident),*)=>{impl<S:WorkerStore> WorkerDelegationLedger<S>{
        $(pub fn $name(&mut self,id:&str,claim:&str)->Result<Value,String>{
            if id.is_empty() || claim.is_empty(){return Err("Invalid claim".into())}
            self.apply(if stringify!($name)=="drop_claim"{"delegation.drop"}else{concat!("delegation.",stringify!($name))},json!({"delegation_id":id,"claim_id":claim}))
        })*
    }};
}
claim_operations!(claim, ack, defer, release, drop_claim);

pub fn lookup_receipt_refusal_fields(key: &str) -> Option<&'static str> {
    match key {
        "delegation_capacity" => Some("outstanding_reports"),
        _ => None,
    }
}

crate::native::inputs::required! {
    Item {
        delegation_id,
    }
    Payload {
        siblings,
        task,
    }
    Receipt {
        refused,
    }
    Record {
        dispatched_at,
    }
    Route {
        parent_session_id,
    }
    Sibling {
        task,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Receipt {
        refused ["refused"],
    }
}

crate::native::inputs::assign! {
    Payload {
        set_siblings ["siblings"],
    }
}
