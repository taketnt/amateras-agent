use super::{
    client::ConnectorClient,
    config::MAX_CALLS_PER_DISPATCH,
    errors::{FailureKind, Surface, ToolGatewayError},
    file_storage::FileHost,
    files::{execute_with_files, model_parameters},
    merge::{
        error_entry, fill_remote_failure, render_remote_entry, settle, CallTrace, PlannedCall,
    },
    names::{parse_connector_name, vendor_slug_candidates},
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
pub const SIGN_IN_EXPIRED: &str = "sign_in_expired";
pub const UNREACHABLE: &str = "unreachable";
pub const NOT_SET_UP: &str = "not_set_up";
pub struct ConnectorLeg {
    pub payload: Value,
    pub failure: Option<&'static str>,
}
impl Default for ConnectorLeg {
    fn default() -> Self {
        Self {
            payload: json!({}),
            failure: None,
        }
    }
}
fn failed(e: &ToolGatewayError) -> ConnectorLeg {
    let failure = match e.kind {
        FailureKind::Unavailable => None,
        FailureKind::Auth if e.code == NOT_SET_UP => Some(NOT_SET_UP),
        FailureKind::Auth
            if e.status == Some(401)
                || matches!(
                    e.code.to_ascii_uppercase().as_str(),
                    "UNAUTHORIZED" | "INVALID_TOKEN" | "TOKEN_EXPIRED"
                ) =>
        {
            Some(SIGN_IN_EXPIRED)
        }
        FailureKind::Auth => None,
        _ => Some(UNREACHABLE),
    };
    ConnectorLeg {
        payload: json!({}),
        failure,
    }
}
struct Entry {
    scope: String,
    slug: String,
    row: Value,
    expires: Instant,
}
#[derive(Default)]
pub struct SchemaCache {
    entries: VecDeque<Entry>,
}
impl SchemaCache {
    pub fn clear_native_schema_cache(&mut self) {
        self.entries.clear();
    }
    fn remember(&mut self, scope: &str, schemas: &Value) {
        if scope.is_empty() {
            return;
        }
        let now = Instant::now();
        self.entries.retain(|e| e.expires > now);
        if let Some(items) = schemas.as_object() {
            for (slug, row) in items {
                if row["source"] != "native"
                    && !row["connector"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("artifacts"))
                {
                    continue;
                }
                self.entries.retain(|e| e.scope != scope || e.slug != *slug);
                self.entries.push_back(Entry {
                    scope: scope.into(),
                    slug: slug.clone(),
                    row: row.clone(),
                    expires: now + Duration::from_secs(300),
                });
                while self.entries.len() > 512 {
                    self.entries.pop_front();
                }
            }
        }
    }
    fn get(&self, scope: &str, connector: &str, keys: &[String]) -> Option<&Value> {
        let now = Instant::now();
        keys.iter().find_map(|k| {
            self.entries
                .iter()
                .find(|e| {
                    e.scope == scope
                        && e.slug == *k
                        && e.expires > now
                        && e.row["connector"]
                            .as_str()
                            .is_some_and(|c| c.eq_ignore_ascii_case(connector))
                })
                .map(|e| &e.row)
        })
    }
}
pub fn connector_search_hits(
    client: &mut ConnectorClient<'_>,
    cache: &mut SchemaCache,
    queries: &[Value],
) -> ConnectorLeg {
    if !client.available() || queries.is_empty() {
        return ConnectorLeg::default();
    }
    match client.search(queries) {
        Ok(payload) => {
            cache.remember(client.scope(), &payload["schemas"]);
            ConnectorLeg {
                payload,
                failure: None,
            }
        }
        Err(e) => failed(&e),
    }
}
pub fn connector_describe(
    client: &mut ConnectorClient<'_>,
    cache: &mut SchemaCache,
    names: &[String],
    device: bool,
) -> ConnectorLeg {
    if !client.available() {
        return ConnectorLeg::default();
    }
    let mut wanted = vec![];
    let mut keys = vec![];
    let mut tools = json!({});
    for name in names {
        let Some(n) = parse_connector_name(name) else {
            continue;
        };
        if !client.config.connector_allowed(n.connector) {
            continue;
        }
        let candidates = vendor_slug_candidates(n.connector, n.tool);
        if let Some(row) = cache.get(client.scope(), n.connector, &candidates) {
            tools[name.as_str()] = description(row, device);
        } else {
            for s in &candidates {
                if !keys.contains(s) {
                    keys.push(s.clone());
                }
            }
            wanted.push((n, candidates));
        }
    }
    if !keys.is_empty() {
        let found = match client.schemas(&keys) {
            Ok(x) => x,
            Err(e) => return failed(&e),
        };
        cache.remember(client.scope(), &found["schemas"]);
        for (name, candidates) in wanted {
            if let Some(row) = schema_for(&found, name.connector, &candidates) {
                tools[name.raw] = description(row, device);
            }
        }
    } else if tools == json!({}) {
        return ConnectorLeg::default();
    }
    ConnectorLeg {
        payload: json!({"tools":tools}),
        failure: None,
    }
}
fn schema_for<'a>(found: &'a Value, connector: &str, candidates: &[String]) -> Option<&'a Value> {
    candidates.iter().find_map(|s| {
        found["schemas"].get(s).filter(|row| {
            row["connector"]
                .as_str()
                .is_some_and(|c| c.eq_ignore_ascii_case(connector))
                && row["tool"]
                    .as_str()
                    .is_some_and(|t| candidates.iter().any(|k| k == t))
        })
    })
}
fn description(row: &Value, device: bool) -> Value {
    json!({"description":row["description"],"parameters":model_parameters(&row["input_schema"],row["file_downloadable"].as_bool(),device)})
}
/// Re-read the account's schema before staging. No fallback send or automatic retries.
pub fn run_remote(
    client: &mut ConnectorClient<'_>,
    host: &mut dyn FileHost,
    planned: &[PlannedCall],
    surface: Surface,
    utc_stamp: &str,
) -> Vec<Value> {
    if planned.len() > MAX_CALLS_PER_DISPATCH {
        return fill_remote_failure(planned, "Too many connector calls.", "INVALID_ARGUMENTS");
    }
    planned
        .iter()
        .map(|plan| {
            let error =
                |code: &str, message: &str| error_entry(plan.position, &plan.name, code, message);
            if !client.available()
                || !client.config.connector_allowed(&plan.connector)
                || !parse_connector_name(&plan.name)
                    .is_some_and(|n| n.connector == plan.connector && n.tool == plan.tool)
            {
                return error(
                    "TOOL_NOT_ALLOWED",
                    "Connector is disabled or not authorized.",
                );
            }
            let candidates = vendor_slug_candidates(&plan.connector, &plan.tool);
            let found = match client.schemas(&candidates) {
                Ok(f) => f,
                Err(_) => return error("POLICY_UNAVAILABLE", "Could not verify the tool schema."),
            };
            let Some(row) = schema_for(&found, &plan.connector, &candidates) else {
                return error("TOOL_NOT_ALLOWED", "Tool not listed for this account.");
            };
            let mut trace = CallTrace::default();
            let remote = execute_with_files(client, host, plan, row, &mut trace, utc_stamp);
            settle(render_remote_entry(plan, &remote, surface), &trace, surface)
        })
        .collect()
}
crate::native::inputs::fields! {
    Payload {
        schemas,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error => {},
    }
    Row {
        connector => "",
    }
}

pub const NATIVE_SCHEMA_TTL_SECONDS: f64 = 300.0;
pub const NATIVE_SCHEMA_MAX_ENTRIES: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Schema {
        connector => "",
        description || "",
        file_downloadable,
        input_schema || {},
        source,
    }
}

crate::native::inputs::required! {
    Entry {
        error,
    }
    Payload {
        schemas,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claims {
        flags,
        org_id || "",
        sub_field ["sub"],
    }
    Miss {
        account,
    }
}

crate::native::inputs::checks! {
    Schema {
        source_is_native ["source"] eq => "native",
    }
}

crate::native::inputs::normalized! {
    Row {
        connector_lower ["connector"] lower true false => "",
    }
    Schema {
        connector_lower ["connector"] lower true false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_requires_exact_account() {
        let mut cache = SchemaCache::default();
        cache.remember("a", &json!({"X_TOOL":{"source":"native","connector":"x"}}));
        let keys = vendor_slug_candidates("x", "TOOL");
        assert!(cache.get("a", "x", &keys).is_some());
        assert!(cache.get("b", "x", &keys).is_none());
        cache.clear_native_schema_cache();
        assert!(cache.get("a", "x", &keys).is_none());
    }
}
