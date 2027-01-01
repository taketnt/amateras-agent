use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/memory/pending", "list_pending_memory")
        .router("memory_pending")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/memory/pending/{pending_id}/approve",
        "approve_pending_memory",
    )
    .router("memory_pending")
    .body("PendingMemoryActionBody", false)
    .params(&[
        Param::new("pending_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/memory/pending/{pending_id}/discard",
        "discard_pending_memory",
    )
    .router("memory_pending")
    .body("PendingMemoryActionBody", false)
    .params(&[
        Param::new("pending_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
];

crate::native::inputs::fields! {
    Payload {
        action,
        operations,
        summary,
        target,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        action,
        created_at => 0.0,
        id,
        origin,
        payload,
        summary,
        target,
    }
}

crate::native::inputs::required! {
    Rec {
        id,
    }
    Result {
        cron_warning,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Result {
        cron_warning,
    }
}

crate::native::inputs::checks! {
    Result {
        has_cron_warning ["cron_warning"] truthy,
    }
}

use super::_common::settings_owner;
use crate::{
    approval::write_approval::{self as queue, MEMORY},
    hermes_cli::{
        web_deps::{Host, Invocation},
        web_server_sessions::Response as Reply,
    },
    tools::memory_tool_store::{as_text, plan_pending, LiveEntries, MemoryPlan},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn is_pending_memory_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    One(String),
    All,
    Reviewed(Vec<String>),
}
impl Selection {
    pub fn parse(id: &str, body: &Value) -> Result<Self, u16> {
        if is_pending_memory_id(id) {
            return Ok(Self::One(id.into()));
        }
        if !id.eq_ignore_ascii_case("all") {
            return Err(400);
        }
        if body["ids"].is_null() {
            return Ok(Self::All);
        }
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        for item in body["ids"].as_array().ok_or(422u16)? {
            let key = item
                .as_str()
                .filter(|k| is_pending_memory_id(k))
                .ok_or(400u16)?;
            if seen.insert(key) {
                selected.push(key.to_owned())
            }
        }
        Ok(Self::Reviewed(selected))
    }
    pub fn targets(self, records: Vec<Value>) -> Result<Vec<Value>, u16> {
        if self == Self::All {
            return Ok(records);
        }
        let mut by_id = records
            .into_iter()
            .filter_map(|r| Some((r["id"].as_str()?.to_owned(), r)))
            .collect::<BTreeMap<_, _>>();
        match self {
            Self::One(id) => Ok(vec![by_id.remove(&id).ok_or(404u16)?]),
            Self::Reviewed(keys) => Ok(keys.iter().filter_map(|k| by_id.remove(k)).collect()),
            Self::All => unreachable!(),
        }
    }
}
fn first(fields: &[&Value], fallback: &str) -> String {
    fields
        .iter()
        .map(|v| as_text(v))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.into())
}
pub fn review_item(
    record: &Value,
    live: &mut LiveEntries,
    read: impl FnMut(&str) -> Result<Vec<String>, u16>,
) -> Value {
    let payload = &record["payload"];
    let result = live.preview(payload, read);
    let failed = result.is_err();
    let ops = result.unwrap_or_default();
    let fallback = |key: &str| if failed { &record[key] } else { &Value::Null };
    let summary = if failed {
        first(&[&payload["summary"], &record["summary"]], "")
    } else {
        as_text(&record["summary"])
    };
    let created = if record["created_at"].is_number() {
        record["created_at"].clone()
    } else {
        json!(0.0)
    };
    json!({"id":as_text(&record["id"]),"origin":first(&[&record["origin"]],"foreground"),
 "target":first(&[&payload["target"],fallback("target")],"memory"),"action":first(&[&payload["action"],fallback("action")],""),
 "created_at":created,"summary":summary,"stale":ops.iter().any(|o|o["stale"]==true),"unpinned":failed||ops.iter().any(|o|o["pinned"]!=true),"operations":ops})
}

/// The host holds one profile lease through the entire review, including queue cleanup.
pub trait Review {
    fn home(&self) -> &Path;
    fn enabled(&self) -> bool;
    fn entries(&self, target: &str) -> Result<Vec<String>, u16>;
    fn limit(&self, target: &str) -> Option<usize>;
    fn authorize_record(&self, record: &Value, approve: bool) -> bool;
    /// Return a receipt only for this exact record, to retry cleanup without applying twice.
    fn receipt(&self, record: &Value) -> Option<Value>;
    /// Compare the live entries under lock, publish atomically and record a receipt.
    fn commit(&self, record: &Value, before: &[String], plan: &MemoryPlan)
        -> Result<Value, String>;
    fn pending(&self) -> Result<Vec<Value>, u16> {
        queue::list_pending(self.home(), MEMORY).map_err(|_| 503)
    }
    fn discard(&self, record: &Value) -> bool {
        let Some(id) = record["id"].as_str() else {
            return false;
        };
        queue::get_pending(self.home(), MEMORY, id).as_ref() == Some(record)
            && queue::discard_pending(self.home(), MEMORY, id).unwrap_or(false)
    }
}
pub trait ReviewStore {
    fn acquire(&self) -> Result<Box<dyn Review + '_>, u16>;
}
fn apply(review: &dyn Review, record: &Value) -> Result<Value, String> {
    if let Some(receipt) = review.receipt(record) {
        return Ok(receipt);
    }
    let payload = &record["payload"];
    let target = payload["target"]
        .as_str()
        .filter(|s| matches!(*s, "user" | "memory"))
        .ok_or("Invalid target")?;
    let limit = review.limit(target).ok_or("Memory target disabled")?;
    let before = review.entries(target).map_err(|_| "Memory unavailable")?;
    let plan = plan_pending(payload, &before, limit)?;
    review.commit(record, &before, &plan)
}
pub fn act(review: &dyn Review, selection: Selection, approve: bool) -> Reply {
    let records = selection.targets(review.pending()?)?;
    let mut count = 0;
    let mut failed = Vec::new();
    let mut warnings = Vec::new();
    for record in records {
        let id = record["id"].as_str().unwrap_or_default();
        let failure = |message: &str| json!({"id":id,"error":message});
        if !is_pending_memory_id(id) || !review.authorize_record(&record, approve) {
            failed.push(failure("Review not authorized"));
            continue;
        }
        if approve {
            let result = match apply(review, &record) {
                Ok(result) => result,
                Err(message) => {
                    failed.push(failure(&message));
                    continue;
                }
            };
            if !review.discard(&record) {
                warnings.push(format!("{id}: Memory change was applied, but the pending entry could not be cleared from the queue."))
            }
            if let Some(warning) = result["cron_warning"].as_str().filter(|s| !s.is_empty()) {
                warnings.push(format!("{id}: {warning}"))
            }
        } else if !review.discard(&record) {
            failed.push(failure("Could not discard pending memory write."));
            continue;
        }
        count += 1;
    }
    let mut result =
        json!({"ok":failed.is_empty(),"failed":failed,"remaining":review.pending()?.len()});
    if approve {
        result["applied"] = count.into();
        result["warnings"] = json!(warnings)
    } else {
        result["discarded"] = count.into()
    }
    Ok(result)
}
pub struct MemoryReview<'a> {
    pub profiles: BTreeMap<String, &'a dyn ReviewStore>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for MemoryReview<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "list_pending_memory") => true,
                ("POST", "approve_pending_memory" | "discard_pending_memory") => {
                    self.writable && call.principal.is_some_and(|p| p.local_owner)
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let owner = settings_owner(&call, self.default_profile)?;
        let store = self.profiles.get(owner).ok_or(404u16)?;
        let op = call.request.route.operation;
        if op == "list_pending_memory" {
            let review = store.acquire()?;
            let mut live = LiveEntries::default();
            let items = review
                .pending()?
                .iter()
                .map(|record| review_item(record, &mut live, |target| review.entries(target)))
                .collect::<Vec<_>>();
            return Ok(json!({"write_approval":review.enabled(),"items":items}));
        }
        if self.profiles.len() > 1 && args["profile"].as_str().is_none_or(str::is_empty) {
            return Err(400);
        }
        let selection = Selection::parse(
            args["pending_id"].as_str().ok_or(400u16)?,
            call.json.unwrap_or(&Value::Null),
        )?;
        act(
            store.acquire()?.as_ref(),
            selection,
            op == "approve_pending_memory",
        )
    }
}
