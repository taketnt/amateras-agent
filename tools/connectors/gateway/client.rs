//! No network implementation. A local host grants a one-use permit for each exact payload.
use super::{
    config::ConnectorConfig,
    errors::{opt_str, parse_gateway_error, FailureKind, GatewayResult, ToolGatewayError as Error},
    merge::{CallTrace, PlannedCall, REFUSED_SEND, UNANSWERED_SEND},
    wire::*,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub retry_after_seconds: Option<f64>,
}
pub struct Request<'a> {
    pub scope: &'a str,
    pub path: &'static str,
    pub body: &'a Value,
    pub timeout_seconds: u64,
}
pub trait LocalHost {
    /// Opaque, non-secret profile/account/policy generation identifier.
    fn scope(&self) -> &str;
    fn approve(&mut self, request: &Request<'_>) -> bool;
    /// Atomically consume the permit, checking the live scope and exact request before dispatch.
    /// No credential forwarding, redirects, retries or network fallbacks.
    fn execute_once(&mut self, request: &Request<'_>) -> GatewayResult<Reply>;
}
pub struct ConnectorClient<'a> {
    pub config: &'a ConnectorConfig,
    host: &'a mut dyn LocalHost,
    scope: String,
}
fn invalid(s: &str) -> Error {
    Error::new("GATEWAY_ERROR", s)
}
fn forbidden() -> Error {
    Error::refuse(
        "TOOL_NOT_ALLOWED",
        "Local connector permission missing or account changed.",
    )
}
fn mask(found: &mut Value, cfg: &ConnectorConfig) {
    if cfg.disabled_connectors.is_empty() {
        return;
    }
    let mut known = cfg.disabled_connectors.clone();
    let mut hidden = BTreeSet::new();
    if let Some(s) = found.get_mut("schemas").and_then(Value::as_object_mut) {
        s.retain(|slug, row| {
            let owner = row["connector"].as_str().unwrap_or("");
            known.insert(owner.to_lowercase());
            if !cfg.connector_allowed(owner) {
                hidden.insert(slug.clone());
                return false;
            }
            true
        });
    }
    for r in found["results"].as_array().into_iter().flatten() {
        known.extend(
            r["connectors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_lowercase),
        );
    }
    for r in found
        .get_mut("results")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for k in ["tools", "related_tools"] {
            if let Some(list) = r.get_mut(k).and_then(Value::as_array_mut) {
                list.retain(|v| {
                    let slug = v.as_str().unwrap_or("");
                    !hidden.contains(slug)
                        && known
                            .iter()
                            .filter(|c| {
                                !c.is_empty()
                                    && slug
                                        .to_uppercase()
                                        .starts_with(&format!("{}_", c.to_uppercase()))
                            })
                            .max_by_key(|s| s.len())
                            .is_none_or(|s| cfg.connector_allowed(s))
                });
            }
        }
        if let Some(list) = r.get_mut("connectors").and_then(Value::as_array_mut) {
            list.retain(|v| cfg.connector_allowed(v.as_str().unwrap_or("")));
        }
    }
    for key in ["connections", "known_connectors"] {
        if let Some(list) = found.get_mut(key).and_then(Value::as_array_mut) {
            list.retain(|v| {
                cfg.connector_allowed(v.as_str().or_else(|| v["connector"].as_str()).unwrap_or(""))
            });
        }
    }
}
impl<'a> ConnectorClient<'a> {
    pub fn new(config: &'a ConnectorConfig, host: &'a mut dyn LocalHost) -> Self {
        let scope = host.scope().to_owned();
        Self {
            config,
            host,
            scope,
        }
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    pub fn available(&self) -> bool {
        self.config.enabled && !self.scope.trim().is_empty() && self.host.scope() == self.scope
    }
    fn send(
        &mut self,
        path: &'static str,
        body: &Value,
        timeout_seconds: u64,
    ) -> GatewayResult<Reply> {
        let req = Request {
            scope: &self.scope,
            path,
            body,
            timeout_seconds,
        };
        if !self.available() || !self.host.approve(&req) || !self.available() {
            return Err(forbidden());
        }
        let reply = self.host.execute_once(&req)?;
        if !self.available() {
            return Err(invalid("Account changed after dispatch.").mark_after_gateway_answer());
        }
        Ok(reply)
    }
    fn query(
        &mut self,
        path: &'static str,
        body: &Value,
        model: &str,
        timeout: u64,
    ) -> GatewayResult<Value> {
        let reply = self.send(path, body, timeout)?;
        if !(200..300).contains(&reply.status) {
            return Err(parse_gateway_error(
                reply.status,
                &reply.body,
                reply.retry_after_seconds,
            ));
        }
        normalize(model, &reply.body, false).map_err(|s| invalid(s).mark_after_gateway_answer())
    }
    pub fn search(&mut self, queries: &[Value]) -> GatewayResult<Value> {
        let mut body = normalize("ConnectorSearchRequest", &json!({"queries":queries}), true)
            .map_err(invalid)?;
        for q in body["queries"].as_array_mut().into_iter().flatten() {
            if let Some(m) = q.as_object_mut() {
                m.retain(|_, v| !v.is_null());
            }
        }
        let mut result = self.query(CONNECTOR_SEARCH_PATH, &body, "ConnectorSearchResponse", 30)?;
        mask(&mut result, self.config);
        Ok(result)
    }
    pub fn schemas(&mut self, tools: &[String]) -> GatewayResult<Value> {
        let mut result = self.query(
            CONNECTOR_SCHEMAS_PATH,
            &json!({"tools":tools}),
            "ConnectorSchemasResponse",
            10,
        )?;
        mask(&mut result, self.config);
        Ok(result)
    }
    pub fn list_connectors(&mut self) -> GatewayResult<Vec<Value>> {
        let mut items = vec![];
        let mut seen = BTreeSet::new();
        let mut query = json!({});
        for _ in 0..100 {
            let result = self.query(CONNECTORS_PATH, &query, "ConnectorListResponse", 30)?;
            for mut row in result["items"].as_array().into_iter().flatten().cloned() {
                if !self
                    .config
                    .connector_allowed(row["connector"].as_str().unwrap_or(""))
                {
                    row["enabled"] = json!(false);
                }
                items.push(row);
            }
            let Some(cursor) = opt_str(&result["next_cursor"]) else {
                return Ok(items);
            };
            if !seen.insert(cursor.to_owned()) {
                break;
            }
            query = json!({"cursor":cursor});
        }
        Err(invalid("Invalid connector pagination."))
    }
    pub fn account_status(&mut self, connector: &str) -> GatewayResult<Value> {
        if !self.config.connector_allowed(connector) {
            return Err(forbidden());
        }
        let result = self.query(
            CONNECTOR_ACCOUNTS_PATH,
            &json!({"connector":connector}),
            "ConnectorAccountsResponse",
            30,
        )?;
        if result["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| v["connector"] != connector)
        {
            return Err(invalid("Connector mismatch."));
        }
        Ok(result)
    }
    pub fn execute(&mut self, plan: &PlannedCall, trace: &mut CallTrace) -> Value {
        if !self.config.connector_allowed(&plan.connector) {
            trace.account_unreported = Some(UNANSWERED_SEND.into());
            return json!({"error":{"code":"CONNECTOR_OFF_FOR_AGENT","connector":plan.connector,"message":"This app is turned off for this agent.","hint":"Do not retry under another name."}});
        }
        let body = json!({"call":{"connector":plan.connector,"tool":plan.tool,"arguments":plan.arguments}});
        let reply = match self.send(CONNECTOR_EXECUTE_PATH, &body, 60) {
            Ok(r) => r,
            Err(e) => {
                if e.kind == FailureKind::Refused {
                    trace.account_unreported = Some(REFUSED_SEND.into());
                } else if e.proven_unanswered() {
                    if !trace.staging_answered {
                        trace.account_unreported = Some(UNANSWERED_SEND.into());
                    }
                } else {
                    trace.final_unresolved = true;
                }
                return json!({"error":{"code":e.code,"message":"Connector request did not complete."}});
            }
        };
        let status = reply.status;
        if !(200..300).contains(&status) {
            let failure = parse_gateway_error(status, &reply.body, reply.retry_after_seconds);
            let env = if reply.body["error"].is_object() {
                &reply.body["error"]
            } else {
                &reply.body
            };
            let mut e = normalize("ConnectorExecuteFailure", env, false).unwrap_or_else(
                |_| json!({"code":failure.code,"message":"Connector request failed."}),
            );
            let family = execute_error_family(&failure.code, opt_str(&e["family"]));
            trace.final_unresolved = !failure_settles_call(&failure.code, family, Some(status));
            e["family"] = json!(family);
            if let Some(m) = e.as_object_mut() {
                m.remove("connect_url");
            }
            return json!({"error":e});
        }
        let Ok(result) = normalize("ConnectorExecuteSingleResponse", &reply.body, false) else {
            trace.final_unresolved = true;
            return json!({"error":{"code":"GATEWAY_ERROR","message":"Malformed result."}});
        };
        let mut row = result["result"].clone();
        if opt_str(&row["connector"]).is_some_and(|s| s != plan.connector)
            || opt_str(&row["tool"]).is_some_and(|s| s != plan.tool)
        {
            trace.final_unresolved = true;
            return json!({"error":{"code":"GATEWAY_ERROR","message":"Mismatched tool response."}});
        }
        let usage = &row["data_use"]["requires"];
        if usage
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| !SUPPORTED_DATA_USE.contains(&x.as_str().unwrap_or("")))
        {
            return json!({"account":row["account"],"notice":{"code":"RESULT_WITHHELD","message":"Call completed. Result withheld due to unsupported data-use requirements.","hint":"Do not repeat this operation."}});
        }
        let required = usage.clone();
        row["data_use"] = required;
        row
    }
}
crate::native::patterns::compiled!(
    LOGGED_REASON_URL_PATTERN,
    r#"[A-Za-z][A-Za-z0-9+.-]*://\S+"#
);

crate::native::inputs::fields! {
    Payload {
        code,
        error,
        family,
        issues,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        code || "",
        family,
        status,
    }
    Item {
        connector => "",
    }
    Result {
        account,
        connectors,
        error,
    }
    Row {
        connector => "",
    }
}

pub const DEFAULT_TIMEOUT_SECONDS: f64 = 30.0;
pub const EXECUTE_TIMEOUT_SECONDS: f64 = 60.0;
pub const SEARCH_TIMEOUT_SECONDS: f64 = 30.0;
pub const SCHEMAS_TIMEOUT_SECONDS: f64 = 10.0;
pub const STORAGE_TIMEOUT_SECONDS: f64 = 60.0;
pub const STORAGE_CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_RETRIES: usize = 1;
pub const MAX_RETRY_AFTER_SECONDS: f64 = 10.0;
pub const MAX_LOGGED_REASON_CHARS: usize = 300;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        code,
    }
    Schema {
        connector => "",
    }
}

crate::native::inputs::required! {
    Found {
        schemas,
    }
    Payload {
        code,
    }
    Result {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    First {
        msg,
    }
    Found {
        connections => [],
        results => [],
        schemas => {},
    }
    Issue {
        path,
    }
    Text {
        details => "",
        message => "",
    }
}

crate::native::inputs::assign! {
    Entry {
        set_account ["account"],
        set_data_use ["data_use"],
        set_files ["files"],
        set_untrusted ["untrusted"] => true,
    }
    Error {
        set_details ["details"],
        set_family ["family"],
        set_request_id ["request_id"],
        set_status ["status"],
    }
    Found {
        set_connections ["connections"],
        set_schemas ["schemas"],
    }
    Item {
        set_enabled ["enabled"] => false,
    }
    Result {
        set_connectors ["connectors"],
    }
    Withheld {
        set_account ["account"],
        set_error ["error"],
        set_notice ["notice"],
    }
}

crate::native::inputs::checks! {
    Payload {
        family_is_null ["family"] eq => null,
    }
}

crate::native::inputs::normalized! {
    Item {
        connector_lower ["connector"] lower true false => "",
    }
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
    struct Host {
        changed: bool,
    }
    impl LocalHost for Host {
        fn scope(&self) -> &str {
            if self.changed {
                "b"
            } else {
                "a"
            }
        }
        fn approve(&mut self, _: &Request<'_>) -> bool {
            self.changed = true;
            true
        }
        fn execute_once(&mut self, _: &Request<'_>) -> GatewayResult<Reply> {
            panic!("changed account")
        }
    }
    #[test]
    fn changed_account_stops_dispatch() {
        let mut h = Host { changed: false };
        let c = ConnectorConfig::from_raw(&json!(true));
        assert!(ConnectorClient::new(&c, &mut h).search(&[]).is_err());
    }
}
