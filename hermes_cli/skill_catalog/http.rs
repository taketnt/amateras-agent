//! Request-scoped routing. The host supplies the selected profile's service,
//! its destructive-action gate and the ordinary skills handler.
use super::{service::Service, validation::CatalogError as Error};
use serde_json::{json, Value};

pub struct Request<'a> {
    pub path: &'a str,
    pub method: &'a str,
    pub query: &'a [(String, String)],
    pub body: &'a [u8],
}
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}
impl Response {
    fn ok(body: Value) -> Self {
        Self {
            status: 200,
            headers: vec![],
            body,
        }
    }
}
impl From<Error> for Response {
    fn from(e: Error) -> Self {
        Self {
            status: e.status,
            headers: vec![],
            body: e.payload(),
        }
    }
}
pub fn missing_extension(req: &Request<'_>) -> Response {
    if req.method == "POST" {
        Response {
            status: 405,
            headers: vec![("Allow".into(), "GET".into())],
            body: json!({"detail":"Method Not Allowed"}),
        }
    } else {
        Response {
            status: 404,
            headers: vec![],
            body: json!({"detail":format!("No such API endpoint: {}",req.path)}),
        }
    }
}
pub fn provider_reference(value: &str) -> bool {
    value.trim_start().strip_prefix("plugin.").is_some_and(|s| {
        s.contains(':') || (s.len() >= 64 && s.bytes().take(64).all(|b| b.is_ascii_hexdigit()))
    })
}
fn fields(v: &Value, required: &[&str], optional: &[&str]) -> Result<(), Error> {
    if v.as_object().is_some_and(|o| {
        required.iter().all(|k| o.contains_key(*k))
            && o.keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    }) {
        Ok(())
    } else {
        Err(Error::new(
            "invalid_request",
            "Invalid catalog request fields.",
        ))
    }
}
fn installed_map(s: &Service<'_>) -> Value {
    let mut result = json!({});
    for e in s.entries() {
        if let Ok(rows) = s.pages(&e, "installed", json!({"limit":100})) {
            for row in rows {
                if let Some(key) = row["identifier"].as_str() {
                    result[key] = json!({"name":row["name"],"trust_level":"community","scan_verdict":"unknown"});
                }
            }
        }
    }
    result
}
fn updates(s: &Service<'_>) -> (Vec<Value>, Vec<Value>) {
    let (mut rows, mut errors) = (vec![], vec![]);
    for e in s.entries() {
        match s.pages(&e, "check", json!({"ids":[]})) {
            Ok(items) => rows.extend(
                items
                    .into_iter()
                    .filter(|v| v["state"] == "update_available"),
            ),
            Err(err) => {
                errors.push(json!({"source":e.source_id,"code":err.code,"message":err.message}))
            }
        }
    }
    (rows, errors)
}
fn search(s: &Service<'_>, params: &Value, source: &str) -> Result<Value, Error> {
    let limit = params["limit"]
        .as_str()
        .unwrap_or("20")
        .trim()
        .parse::<i64>()
        .map_err(|_| Error::new("invalid_request", "Invalid search limit."))?;
    let entries = if source.starts_with("plugin.") {
        vec![s.resolve(&format!("{source}:lookup"))?.0]
    } else {
        s.entries()
    };
    let (mut results, mut errors, mut timed_out) = (vec![], vec![], vec![]);
    let mut counts = json!({});
    let mut cursor = Value::Null;
    for e in entries {
        let page = s.call(&e, "availability", &json!({}), None).and_then(|a| {
            match a["state"].as_str() {
                Some("ready") => {}
                _ if source == "all" => return Ok(None),
                Some("hidden") => {
                    return Err(Error::new("not_found", "Catalog source is not available."))
                }
                Some("sign_in_required") => {
                    return Err(Error::new(
                        "sign_in_required",
                        "Sign in to search this catalog.",
                    ))
                }
                _ => {
                    return Err(Error::new(
                        "provider_unavailable",
                        "Catalog source is unavailable.",
                    ))
                }
            }
            let token = if source == "all" {
                &Value::Null
            } else {
                &params["cursor"]
            };
            s.call(
                &e,
                "search",
                &json!({"query":params["q"].as_str().unwrap_or(""),"limit":limit,"cursor":token}),
                None,
            )
            .map(Some)
        });
        match page {
            Ok(Some(data)) => {
                if let Some(items) = data["items"].as_array() {
                    counts[e.source_id.as_str()] = json!(items.len());
                    results.extend(items.iter().cloned());
                }
                if source != "all" {
                    cursor = data["next_cursor"].clone();
                }
            }
            Ok(None) => {}
            Err(err) => {
                if err.code == "timeout" {
                    timed_out.push(e.source_id.clone());
                }
                errors.push(json!({"source":e.source_id,"code":err.code,"message":err.message}));
            }
        }
    }
    Ok(
        json!({"results":results,"source_counts":counts,"timed_out":timed_out,"provider_errors":errors,
        "next_cursor":cursor,"installed":installed_map(s)}),
    )
}
fn action(s: &Service<'_>, body: &Value, id: &str, route: &str) -> Result<Value, Error> {
    match route {
        "preview" => {
            fields(body, &["identifier"], &["profile", "version"])?;
            s.read("inspect", id, json!({"version":body["version"]}))
        }
        "review" => {
            fields(body, &["identifier", "action"], &["profile", "version"])?;
            s.review(id, body["action"].as_str().unwrap_or(""), &body["version"])
        }
        "confirm" | "install" | "update" | "uninstall" => {
            fields(
                body,
                &["identifier"],
                &[
                    "profile",
                    "action",
                    "review_token",
                    "acknowledgements",
                    "name",
                ],
            )?;
            s.resolve(id)?;
            let token = body.get("review_token").ok_or_else(|| {
                Error::new("review_required", "Review this action before confirming.")
            })?;
            let kind = if route == "confirm" {
                body["action"].as_str().unwrap_or("")
            } else {
                route
            };
            s.confirm(
                id,
                kind,
                token,
                body.get("acknowledgements").unwrap_or(&json!([])),
            )
        }
        _ => Err(Error::new("unsupported", "Catalog action is unsupported.")),
    }
}
fn merge(base: &mut Value, key: &str, extra: Value) -> Result<(), Error> {
    if !base.is_object() {
        return Err(Error::new(
            "invalid_response",
            "Invalid stock skills response.",
        ));
    }
    let field = &mut base[key];
    match (field, extra) {
        (Value::Object(a), Value::Object(b)) => a.extend(b),
        (Value::Array(a), Value::Array(b)) => a.extend(b),
        (v @ Value::Null, b) => *v = b,
        _ => {
            return Err(Error::new(
                "invalid_response",
                "Invalid stock skills response.",
            ))
        }
    }
    Ok(())
}
pub fn delegate<'a>(
    req: &Request<'_>,
    lookup: impl FnOnce(Option<&str>) -> Result<Service<'a>, Error>,
    destructive_profile: impl FnOnce(Option<&str>) -> Result<(), Error>,
    stock: impl FnOnce() -> Response,
) -> Result<Response, Error> {
    if !req.path.starts_with("/api/skills/hub/") {
        return Ok(stock());
    }
    let route = req.path.rsplit('/').next().unwrap_or("");
    let query = Value::Object(
        req.query
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect(),
    );
    let raw = if req.method == "POST" { req.body } else { &[] };
    let mut body = if raw.is_empty() {
        query.clone()
    } else {
        match serde_json::from_slice::<Value>(raw) {
            Ok(v) => v,
            Err(_) => return Ok(stock()),
        }
    };
    if route == "uninstall" && body["name"].as_str().is_some_and(provider_reference) {
        body["identifier"] = body["name"].clone();
    }
    let id = body["identifier"].as_str().unwrap_or("");
    let provider = provider_reference(id);
    let extension = matches!(route, "review" | "confirm");
    let selected = body["profile"].as_str();
    let invalid_profile = !body["profile"].is_null() && selected.is_none();
    let query_profile = query["profile"].as_str();
    if provider || extension {
        if raw.len() > 256 * 1024 {
            return Err(Error::new(
                "request_too_large",
                "Catalog request exceeds 256 KiB.",
            ));
        }
        if invalid_profile || selected.zip(query_profile).is_some_and(|(a, b)| a != b) {
            return Err(Error::new(
                "invalid_request",
                "Conflicting catalog profiles.",
            ));
        }
        if req.query.iter().filter(|(k, _)| k == "profile").count() > 1 {
            return Err(Error::new("invalid_request", "Ambiguous catalog profiles."));
        }
        if provider && id.trim() != id {
            return Err(Error::new(
                "invalid_identifier",
                "Invalid catalog identifier.",
            ));
        }
    } else if invalid_profile {
        return Ok(stock());
    }
    let profile = selected.filter(|s| !s.is_empty()).or(query_profile);
    let s = lookup(profile)?;
    if provider || extension {
        if s.entries().is_empty() {
            if extension && !id.starts_with("plugin.") {
                return Ok(stock());
            }
            s.resolve(id)?;
        }
        if req.method == "POST" {
            destructive_profile(profile)?;
        } else if matches!(route, "confirm" | "install" | "update" | "uninstall") {
            return Ok(missing_extension(req));
        }
        return Ok(Response::ok(action(&s, &body, id, route)?));
    }
    let source = query["source"].as_str().unwrap_or("all");
    if source.starts_with("plugin.") {
        s.resolve(&format!("{source}:lookup"))?;
    }
    if s.entries().is_empty() {
        return Ok(stock());
    }
    if route == "search" && source.starts_with("plugin.") {
        return Ok(Response::ok(search(&s, &query, source)?));
    }
    let mut response = stock();
    if response.status != 200 {
        return Ok(response);
    }
    let data = &mut response.body;
    let aggregate_search = route == "search" && source == "all";
    let stock = matches!(route, "official" | "sources" | "updates" | "update");
    if !(stock || aggregate_search) {
        return Ok(response);
    }
    if !data.is_object() {
        return Err(Error::new(
            "invalid_response",
            "Invalid stock skills response.",
        ));
    }
    match route {
        "search" => {
            let mut extra = search(&s, &query, source)?;
            for key in ["installed", "results", "source_counts", "timed_out"] {
                merge(data, key, extra[key].take())?;
            }
            if extra["provider_errors"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            {
                data["provider_errors"] = extra["provider_errors"].take();
            }
        }
        "official" => {
            let sources = s.sources();
            if !sources.is_empty() {
                data["provider_sources"] = Value::Array(sources);
            }
        }
        "sources" => {
            merge(data, "sources", Value::Array(s.sources()))?;
            merge(data, "installed", installed_map(&s))?;
        }
        _ => {
            let (rows, errors) = updates(&s);
            if route == "updates" {
                merge(data, "updates", Value::Array(rows))?;
            } else {
                data["provider_review_candidates"] = Value::Array(rows);
            }
            if !errors.is_empty() {
                data["provider_errors"] = Value::Array(errors);
            }
        }
    }
    response
        .headers
        .retain(|(k, _)| !k.eq_ignore_ascii_case("content-length"));
    Ok(response)
}
crate::hermes_cli::config::readers! {
    Config {
        plugins,
    }
}

crate::native::inputs::fields! {
    Body {
        acknowledgements => [],
        action,
        identifier,
        name,
        profile,
        version,
    }
    Params {
        cursor,
        limit => "20",
        source => "all",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        plugins || {},
    }
    Params {
        q => "",
    }
    Section {
        disabled || [],
        enabled,
    }
}

crate::native::inputs::required! {
    Body {
        action,
        name,
    }
    Data {
        installed,
        results,
        source_counts,
        sources,
        timed_out,
        updates,
    }
    Extra {
        installed,
        provider_errors,
        results,
        source_counts,
        timed_out,
    }
    Page {
        items,
        next_cursor,
    }
    Query {
        source,
    }
    Row {
        identifier,
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Query {
        profile,
    }
}

crate::native::inputs::assign! {
    Data {
        set_provider_errors ["provider_errors"],
        set_provider_review_candidates ["provider_review_candidates"],
        set_provider_sources ["provider_sources"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classification() {
        assert!(!provider_reference("plugin.example/path"));
        assert!(provider_reference(" plugin.example:id"));
        assert!(provider_reference(&format!("plugin.{}", "F".repeat(64))));
    }
}
