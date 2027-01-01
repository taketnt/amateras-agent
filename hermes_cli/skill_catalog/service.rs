use super::{
    provider::Failure,
    registry::{Entry, Registry},
    validation::{reference, validate_request, validate_result, CatalogError as Error},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static CALLS: AtomicUsize = AtomicUsize::new(0);
struct Permit;
impl Permit {
    fn try_get() -> Result<Self, Error> {
        CALLS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                (v < 4).then_some(v + 1)
            })
            .map(|_| Permit)
            .map_err(|_| Error::new("busy", "Catalog providers are busy. Try again later."))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        CALLS.fetch_sub(1, Ordering::AcqRel);
    }
}
fn budget(method: &str) -> Duration {
    Duration::from_secs(match method {
        "availability" | "installed" => 10,
        "search" => 15,
        "inspect" | "check" => 20,
        _ => 60,
    })
}
pub struct Service<'a> {
    pub registry: &'a Registry,
    pub home: &'a str,
    /// Host-provided random bytes. Neither session credentials nor user input.
    pub random: &'a (dyn Fn() -> [u8; 16] + Sync),
}
impl Service<'_> {
    pub fn entries(&self) -> Vec<Arc<Entry>> {
        self.registry
            .snapshot(self.home)
            .into_iter()
            .filter(|e| e.authorized())
            .collect()
    }
    pub fn resolve<'i>(&self, identifier: &'i str) -> Result<(Arc<Entry>, &'i str), Error> {
        let (source, id) = reference(identifier)
            .ok_or_else(|| Error::new("invalid_identifier", "Invalid catalog identifier."))?;
        self.entries()
            .into_iter()
            .find(|e| e.source_id == source)
            .map(|e| (e, id))
            .ok_or_else(|| {
                Error::new(
                    "not_found",
                    "Catalog source is not registered or consented.",
                )
            })
    }
    pub fn call(
        &self,
        e: &Arc<Entry>,
        method: &str,
        payload: &Value,
        deadline: Option<Instant>,
    ) -> Result<Value, Error> {
        let mut end = Instant::now() + budget(method);
        if let Some(limit) = deadline {
            end = end.min(limit);
        }
        let mut req = validate_request(method, payload)?;
        let authorized = || {
            e.scope == self.home
                && self
                    .registry
                    .snapshot(self.home)
                    .iter()
                    .any(|r| Arc::ptr_eq(e, r))
                && e.authorized()
        };
        let consent = || Error::new("consent_required", "Catalog consent is required.");
        if !authorized() {
            return Err(consent());
        }
        if Instant::now() >= end {
            return Err(Error::new("timeout", "Catalog request timed out."));
        }
        let mut bytes = (self.random)();
        bytes[6] = (bytes[6] & 15) | 64;
        bytes[8] = (bytes[8] & 63) | 128;
        let request_id = format!("{:032x}", u128::from_be_bytes(bytes));
        let deadline_ms = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            + end.saturating_duration_since(Instant::now()))
        .as_millis() as u64;
        req["context"] = json!({"profile_key":format!("{:x}",Sha256::digest(self.home.as_bytes())),"plugin_key":e.plugin_key,
            "request_id":request_id,"deadline_ms":deadline_ms});
        let confirm = method == "confirm";
        let permit = Permit::try_get()?;
        let p = &e.provider;
        let raw = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match method {
            "availability" => p.availability(&req),
            "search" => p.search(&req),
            "inspect" => p.inspect(&req),
            "installed" => p.installed(&req),
            "check" => p.check(&req),
            "review" => p.review(&req),
            "confirm" => p.confirm(&req),
            _ => Err(Failure::Provider),
        }))
        .unwrap_or(Err(Failure::Provider));
        drop(permit);
        let value = raw.map_err(|failure| match failure {
            Failure::Timeout => Error::new(
                if confirm {
                    "outcome_unknown"
                } else {
                    "timeout"
                },
                "Catalog response timed out.",
            ),
            _ if confirm => Error::new("outcome_unknown", "Catalog operation outcome is unknown."),
            _ => Error::new("provider_error", "Catalog provider failed."),
        })?;
        let active = authorized();
        if !active || Instant::now() >= end {
            if confirm {
                return Err(Error::new(
                    "outcome_unknown",
                    "Catalog operation outcome is unknown. Review again to resume.",
                ));
            }
            if !active {
                return Err(consent());
            }
            return Err(Error::new("timeout", "Catalog response timed out."));
        }
        validate_result(method, &value, Some(e)).map_err(|err| {
            if confirm && err.code == "invalid_response" {
                Error::new(
                    "outcome_unknown",
                    "Catalog operation response is invalid. Review again to resume.",
                )
            } else {
                err
            }
        })
    }
    pub fn pages(
        &self,
        e: &Arc<Entry>,
        method: &str,
        mut payload: Value,
    ) -> Result<Vec<Value>, Error> {
        if !matches!(method, "installed" | "search" | "check") || !payload.is_object() {
            return Err(Error::new("invalid_request", "Invalid catalog request."));
        }
        let end = Instant::now() + budget(method);
        let mut seen = HashSet::new();
        let mut rows = vec![];
        payload["cursor"] = Value::Null;
        for _ in 0..100 {
            let page = self.call(e, method, &payload, Some(end))?;
            rows.extend(page["items"].as_array().into_iter().flatten().cloned());
            let Some(cursor) = page["next_cursor"].as_str() else {
                return Ok(rows);
            };
            if !seen.insert(cursor.to_owned()) {
                break;
            }
            payload["cursor"] = json!(cursor);
        }
        Err(Error::new(
            "invalid_response",
            "Catalog pagination is incomplete.",
        ))
    }
    pub fn sources(&self) -> Vec<Value> {
        self.entries()
            .iter()
            .filter_map(|e| {
                let mut state = self
                    .call(e, "availability", &json!({}), None)
                    .unwrap_or_else(|err| json!({"state":"unavailable","message":err.message}));
                if state["state"] == "hidden" {
                    return None;
                }
                state["id"] = json!(e.source_id);
                state["label"] = json!(e.descriptor.label);
                state["searchable"] = json!(true);
                state["provider"] = json!({"id":e.descriptor.name,"plugin_id":e.plugin_key});
                Some(state)
            })
            .collect()
    }
    pub fn read(&self, method: &str, identifier: &str, mut payload: Value) -> Result<Value, Error> {
        let (e, id) = self.resolve(identifier)?;
        if !payload.is_object() || !matches!(method, "inspect" | "review" | "confirm") {
            return Err(Error::new("invalid_request", "Invalid catalog request."));
        }
        payload["id"] = json!(id);
        let data = self.call(&e, method, &payload, None)?;
        if data
            .get("identifier")
            .unwrap_or(&data["entry"]["identifier"])
            != identifier
        {
            return Err(Error::new(
                if method == "confirm" {
                    "outcome_unknown"
                } else {
                    "invalid_response"
                },
                "Catalog response identity changed.",
            ));
        }
        if method == "review" && data["action"] != payload["action"] {
            return Err(Error::new(
                "invalid_response",
                "Catalog review action changed.",
            ));
        }
        if method == "confirm" && data["action"] != payload["action"] {
            return Err(Error::new(
                "outcome_unknown",
                "Catalog operation outcome is unknown.",
            ));
        }
        Ok(data)
    }
    pub fn review(&self, id: &str, action: &str, version: &Value) -> Result<Value, Error> {
        self.read("review", id, json!({"action":action,"version":version}))
    }
    pub fn confirm(
        &self,
        id: &str,
        action: &str,
        token: &Value,
        acks: &Value,
    ) -> Result<Value, Error> {
        self.read(
            "confirm",
            id,
            json!({"action":action,"review_token":token,"acknowledgements":acks}),
        )
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        entry => {},
    }
}

crate::native::inputs::required! {
    Page {
        items,
        next_cursor,
    }
    Result {
        action,
    }
    State {
        state,
    }
}

crate::native::inputs::assign! {
    Request {
        set_context ["context"],
    }
}
