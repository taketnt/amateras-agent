//! A missing or ambiguous readback never authorizes a repeat dispatch.
use super::{
    dispatch_receipts::{canonical, sql, verify},
    effect_occurrences::pending_calls,
    owner_identity::ExecutionOwner,
};
use crate::session_rules::tool_call_entries::{canonical_name, normalize_tool_call_entries};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const READ_ONLY_TOOLS: &[&str] = &[
    "read_file",
    "search_files",
    "session_search",
    "skill_view",
    "skills_list",
    "vision_analyze",
    "web_extract",
    "web_search",
];
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Readback {
    Absent,
    Present,
    Unresolved,
}
pub fn operation_digest(tool: &str, args: &Value) -> String {
    let canon = if args.is_object() {
        canonical(args)
    } else {
        "{}".into()
    };
    format!("{:x}", Sha256::digest(format!("{tool}\0{canon}")))[..24].into()
}
fn underlying(name: &str, args: &Value) -> Result<Vec<(String, Value)>, String> {
    if name.is_empty() {
        return Err("Unknown interrupted tool".into());
    }
    let args = if let Some(raw) = args.as_str() {
        serde_json::from_str::<Value>(raw).map_err(|_| "Malformed tool arguments")?
    } else {
        args.clone()
    };
    if name == "tool_call" {
        let calls = normalize_tool_call_entries(&args)?;
        if calls.is_empty()
            || calls
                .iter()
                .any(|v| v.name == "tool_call" || v.name.is_empty() || !v.arguments.is_object())
        {
            return Err("Unresolved nested operation".into());
        }
        return Ok(calls
            .into_iter()
            .map(|v| (canonical_name(&v.name).into(), v.arguments))
            .collect());
    }
    if !args.is_object() {
        return Err("Unknown tool arguments".into());
    }
    Ok(vec![(canonical_name(name).into(), args)])
}
pub fn uncertain_calls(history: &[Value]) -> Result<Vec<(String, Value, String)>, String> {
    let mut out = vec![];
    for (call, uid) in pending_calls(history) {
        let f = &call["function"];
        let args = f.get("arguments").cloned().unwrap_or_else(|| json!({}));
        for (index, (name, args)) in underlying(f["name"].as_str().unwrap_or(""), &args)?
            .into_iter()
            .enumerate()
        {
            if !READ_ONLY_TOOLS.contains(&name.as_str()) {
                out.push((name, args, format!("{uid}:{index}")))
            }
        }
    }
    Ok(out)
}
pub struct EffectFence {
    owner: ExecutionOwner,
    subagent: String,
    session: String,
    refused: BTreeSet<String>,
}
impl EffectFence {
    pub fn reconcile(
        db: &mut Connection,
        owner: &ExecutionOwner,
        subagent: &str,
        session: &str,
        history: &[Value],
        coerce: impl Fn(&str, &Value) -> Value,
        mut readback: impl FnMut(&str, &Value) -> Readback,
    ) -> Result<Self, String> {
        if subagent.is_empty() || session.is_empty() {
            return Err("Missing recovery identity".into());
        }
        let calls = uncertain_calls(history)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        verify(&tx, owner)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS subagent_effect_fences(
            parent TEXT NOT NULL,child TEXT NOT NULL,session TEXT NOT NULL,operation TEXT NOT NULL,
            tool TEXT NOT NULL,digest TEXT NOT NULL,coerced TEXT NOT NULL,status TEXT NOT NULL,
            PRIMARY KEY(parent,child,operation));",
        )
        .map_err(sql)?;
        let conflict: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM subagent_effect_fences WHERE child=? AND parent<>?)",
                params![subagent, owner.parent],
                |r| r.get(0),
            )
            .map_err(sql)?;
        if conflict {
            return Err("Saved operation belongs to another parent".into());
        }
        tx.execute(
            "UPDATE subagent_effect_fences SET session=? WHERE parent=? AND child=?",
            params![session, owner.parent, subagent],
        )
        .map_err(sql)?;
        for (name, args, occurrence) in calls {
            let digest = operation_digest(&name, &args);
            let operation = operation_digest(&digest, &json!({"occurrence":occurrence}));
            let normalized = coerce(&name, &args);
            if !normalized.is_object() {
                return Err("Invalid normalized arguments".into());
            }
            let coerced = operation_digest(&name, &normalized);
            let status = match readback(&name, &normalized) {
                Readback::Absent => "absent",
                Readback::Present => "present",
                Readback::Unresolved => "unresolved",
            };
            tx.execute("INSERT INTO subagent_effect_fences VALUES(?,?,?,?,?,?,?,?)
                ON CONFLICT(parent,child,operation) DO UPDATE SET status=excluded.status,coerced=excluded.coerced
                WHERE subagent_effect_fences.status='unresolved'",params![owner.parent,subagent,session,operation,name,digest,coerced,status]).map_err(sql)?;
        }
        tx.commit().map_err(sql)?;
        Ok(Self {
            owner: owner.clone(),
            subagent: subagent.into(),
            session: session.into(),
            refused: BTreeSet::new(),
        })
    }
    pub fn carry_fence(&mut self, db: &mut Connection, new_session: &str) -> Result<(), String> {
        if new_session.trim().is_empty() {
            return Err("Missing child session".into());
        }
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        verify(&tx, &self.owner)?;
        tx.execute(
            "UPDATE subagent_effect_fences SET session=? WHERE parent=? AND child=? AND session=?",
            params![new_session, self.owner.parent, self.subagent, self.session],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        self.session = new_session.into();
        Ok(())
    }
    pub fn fenced(&self, db: &Connection) -> Result<Vec<Value>, String> {
        verify(db, &self.owner)?;
        let mut stmt = db
            .prepare(
                "SELECT operation,tool,digest,coerced,status,session FROM subagent_effect_fences
            WHERE parent=? AND child=? AND status<>'absent' ORDER BY operation",
            )
            .map_err(sql)?;
        let mut rows = stmt
            .query(params![self.owner.parent, self.subagent])
            .map_err(sql)?;
        let mut result = vec![];
        while let Some(row) = rows.next().map_err(sql)? {
            let get = |i: usize| row.get::<_, String>(i).map_err(sql);
            if get(5)? != self.session {
                return Err("Stale child session".into());
            }
            result.push(json!({"operation":get(0)?,"tool":get(1)?,"digests":[get(2)?,get(3)?],"status":get(4)?}));
        }
        Ok(result)
    }
    pub fn refusal(
        &mut self,
        db: &Connection,
        tool: &str,
        args: &Value,
    ) -> Result<Option<Value>, String> {
        let records = self.fenced(db)?;
        for (name, args) in underlying(tool, args)? {
            let digest = operation_digest(&name, &args);
            if let Some(item) = records.iter().find(|item| {
                item["digests"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|s| s == digest.as_str()))
            }) {
                self.refused.insert(name.clone());
                return Ok(Some(
                    json!({"status":"blocked","operation":item["operation"],"tool":name,"readback":item["status"],
                    "error":"BLOCKED: this operation may have run before restart. Verify the outcome without repeating it."}),
                ));
            }
        }
        Ok(None)
    }
    pub fn take_refusals(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.refused)
    }
}
pub fn fence_note(records: &[Value]) -> String {
    if records.is_empty() {
        return String::new();
    }
    let names = records
        .iter()
        .map(|r| format!("{} ({}, {})", r["tool"], r["operation"], r["status"]))
        .collect::<Vec<_>>()
        .join(", ");
    format!(" These calls may already have taken effect: {names}. Check their effects with a read. Report BLOCKED if uncertain.")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function || {},
    }
    Data {
        ops,
    }
    Entry {
        arguments,
        name || "",
    }
    Record {
        ops => [],
        owner,
        session_id,
    }
}

crate::native::inputs::required! {
    First {
        home,
        subagent_id,
    }
    Item {
        operation,
    }
    Op {
        operation,
        status,
    }
    Record {
        ops,
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    First {
        home,
    }
}

crate::native::inputs::assign! {
    Op {
        set_status ["status"],
    }
}
