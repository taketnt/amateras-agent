//! Project the public fields of an operation or connector listing.
//! Account-wide events must not carry an authorization link or connection ID.
use super::{
    connector_refusals::{Failure, Reply},
    contracts::registry::{lookup, v1, Kind},
};
use crate::{
    agent::redact::diagnostic,
    tools::connectors::{
        gateway::wire::normalize, operation::ConnectionOperation, portal::policy::valid_slug,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) fn checked(method: &str, result: Value) -> Reply {
    v1(method)
        .ok_or(Failure::Unmounted)?
        .check_output(&result)
        .map_err(|_| Failure::InvalidResponse)?;
    Ok(result)
}

pub(super) fn listing(rows: Vec<Value>) -> Reply {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in rows {
        let mut row =
            normalize("ConnectorListItem", &raw, false).map_err(|_| Failure::InvalidResponse)?;
        let key = row["connector"]
            .as_str()
            .filter(|s| valid_slug(s))
            .ok_or(Failure::InvalidResponse)?;
        if !seen.insert(key.to_owned()) {
            return Err(Failure::InvalidResponse);
        }
        if let Some(reason) = row["status_reason"].as_str() {
            row["status_reason"] = json!(diagnostic(reason));
        }
        result.push(row);
    }
    Ok(json!({"available":true,"connectors":result}))
}

pub fn snapshot(op: &ConnectionOperation) -> Reply {
    let mut result = op.snapshot();
    result["settled"] = json!(op.settled());
    for target in result["targets"]
        .as_array_mut()
        .ok_or(Failure::InvalidResponse)?
    {
        for key in ["detail", "instructions", "server_instructions"] {
            if let Some(raw) = target[key].as_str() {
                target[key] = json!(diagnostic(raw));
            }
        }
    }
    checked("connectors.operation.status", result)
}

pub fn update(op: &ConnectionOperation, owner: &Value) -> Reply {
    let mut payload = snapshot(op)?;
    if owner["type"] == "account" {
        for target in payload["targets"]
            .as_array_mut()
            .ok_or(Failure::InvalidResponse)?
        {
            let fields = target.as_object_mut().ok_or(Failure::InvalidResponse)?;
            fields.remove("connect_url");
            fields.remove("connection_id");
        }
    }
    payload["owner"] = owner.clone();
    lookup(Kind::Event, "connection.update")
        .ok_or(Failure::Unmounted)?
        .check_input(&payload)
        .map_err(|_| Failure::InvalidResponse)?;
    Ok(payload)
}
