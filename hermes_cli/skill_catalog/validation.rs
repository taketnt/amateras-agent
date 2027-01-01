//! Bounded wire validation. Only fields declared by the selected schema survive.
use super::{identity::valid_name, registry::Entry};
use serde_json::{json, Value};
use std::collections::HashSet;

fn status(code: &str) -> Option<u16> {
    Some(match code {
        "invalid_request" | "invalid_identifier" => 400,
        "not_found" => 404,
        "request_too_large" => 413,
        "provider_unavailable" => 503,
        "consent_required" | "permission_denied" | "policy_denied" => 403,
        "sign_in_required" => 401,
        "unsupported" => 422,
        "review_required"
        | "acknowledgement_required"
        | "review_expired"
        | "review_changed"
        | "ownership_conflict" => 409,
        "busy" => 429,
        "timeout" => 504,
        "outcome_unknown" => 202,
        "provider_error" | "invalid_response" => 502,
        _ => return None,
    })
}
#[derive(Debug, Clone)]
pub struct CatalogError {
    pub code: String,
    pub message: String,
    pub status: u16,
}
impl CatalogError {
    pub fn new(code: &str, message: &str) -> Self {
        let code = if status(code).is_some() {
            code
        } else {
            "provider_error"
        };
        let message = if text(message, 0, 2048, true) {
            message
        } else {
            "Catalog request failed."
        };
        Self {
            code: code.into(),
            message: message.into(),
            status: status(code).unwrap_or(502),
        }
    }
    pub fn payload(&self) -> Value {
        json!({"ok":false,"error":{"code":self.code,"message":self.message}})
    }
}
impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CatalogError {}
fn text(s: &str, min: usize, max: usize, descr: bool) -> bool {
    (min..=max).contains(&s.chars().count())
        && s.chars()
            .all(|c| !c.is_control() || (descr && matches!(c, '\t' | '\n')))
}
fn id(s: &str, max: usize, extra: &str) -> bool {
    s.len() <= max
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || extra.as_bytes().contains(&c))
}
fn source(s: &str) -> bool {
    s.strip_prefix("plugin.")
        .and_then(|r| r.split_once('.'))
        .is_some_and(|(hash, name)| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && valid_name(name)
        })
}
pub fn reference(s: &str) -> Option<(&str, &str)> {
    s.split_once(':')
        .filter(|(a, b)| source(a) && id(b, 192, "._~-"))
}
fn path(s: &str) -> bool {
    s.len() <= 1024
        && text(s, 1, 1024, false)
        && !s.contains(['\\', ':'])
        && s.split('/')
            .all(|p| !matches!(p, "" | "." | "..") && p.len() <= 255)
}
fn bounded(value: &Value, max: usize) -> bool {
    let mut pending = vec![(value, 0)];
    while let Some((node, d)) = pending.pop() {
        if d > 128 {
            return false;
        }
        match node {
            Value::Array(a) => pending.extend(a.iter().map(|v| (v, d + 1))),
            Value::Object(a) => pending.extend(a.values().map(|v| (v, d + 1))),
            _ => {}
        }
    }
    serde_json::to_vec(value).is_ok_and(|v| v.len() <= max)
}

fn request_schema(method: &str) -> Option<&'static str> {
    Some(match method {
        "availability" => "",
        "search" => "query:query limit:limit cursor:?token",
        "inspect" => "id:item version:?version",
        "installed" => "limit:limit cursor:?token",
        "check" => "ids:ids cursor:?token",
        "review" => "action:action id:item version:?version",
        "confirm" => "action:action id:item review_token:token acknowledgements:acks",
        _ => return None,
    })
}
fn object(v: &Value, schema: &str, e: Option<&Entry>) -> Option<Value> {
    let obj = v.as_object()?;
    let mut result = json!({});
    for field in schema.split_whitespace() {
        let (key, kind) = field.split_once(':')?;
        result[key] = validate(kind, obj.get(key)?, e)?;
    }
    Some(result)
}
fn list(
    v: &Value,
    kind: &str,
    max: usize,
    unique: Option<&str>,
    e: Option<&Entry>,
) -> Option<Value> {
    let values = v.as_array()?;
    if values.len() > max {
        return None;
    }
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    for raw in values {
        let x = validate(kind, raw, e)?;
        if let Some(key) = unique {
            let value = if key.is_empty() { &x } else { &x[key] };
            if !seen.insert(value.as_str()?.to_owned()) {
                return None;
            }
        }
        output.push(x);
    }
    Some(Value::Array(output))
}
fn validate(kind: &str, v: &Value, e: Option<&Entry>) -> Option<Value> {
    if let Some(inner) = kind.strip_prefix('?') {
        return if v.is_null() {
            Some(Value::Null)
        } else {
            validate(inner, v, e)
        };
    }
    let pass=match kind{
        "bool"=>v.is_boolean(),
        "null"=>v.is_null(),
        "size"|"time"|"line"|"limit"=>{
            let (min,max)=match kind{"line"=>(1,2147483647),"limit"=>(1,100),"time"=>(1,9007199254740991u64),_=>(0,9007199254740991)};
            (min..=max).contains(&v.as_u64()?)
        }
        "ids"=>return list(v,"item",100,None,e),
        "acks"=>return list(v,"item",1000,Some(""),e),
        "actions"=>return list(v,"action",3,Some(""),e),
        "tags"=>return list(v,"tag",32,None,e),
        "files"=>return list(v,"file",2000,None,e),
        "findings"=>return list(v,"finding",1000,Some("id"),e),
        "guidance"=>return list(v,"setup",100,Some("id"),e),
        "file"=>return object(v,"path:path size:size change:add|replace|remove|unchanged",e),
        "finding"=>return object(v,"id:item severity:info|low|medium|high|critical category:tag file:?path line:?line description:desc acknowledgement_required:bool",e),
        "scan"=>return object(v,"verdict:verdict policy:allow|acknowledge|block|unavailable summary:desc findings:findings complete:bool",e),
        "setup"=>return object(v,"id:item summary:summary detail:desc",e),
        "provider"=>return object(v,"id:name plugin_id:key label:label version:?version author:?revision managed_state:managed scan_verdict:verdict actions:actions",e),
        "entry"=>{
            let mut x=object(v,"id:item name:revision description:desc source:source identifier:ref trust_level:revision repo:null path:null tags:tags provider:provider",e)?;
            if reference(x["identifier"].as_str()?)?.1!=x["id"].as_str()?{return None;}
            x["trust_level"]=json!("community");
            if let Some(owner)=e{
                x["source"]=json!(owner.source_id);
                x["provider"]["id"]=json!(owner.descriptor.name);
                x["provider"]["plugin_id"]=json!(owner.plugin_key);
                x["provider"]["label"]=json!(owner.descriptor.label);
            }
            return Some(x);
        }
        "installation"=>{
            let x=object(v,"identifier:ref name:revision target_relative_path:path installed_version:?version latest_version:?version managed_state:managed installation_revision:?revision actions:actions",e)?;
            if matches!(x["managed_state"].as_str()?, "installed"|"pending") && !x["actions"].as_array()?.is_empty() && x["installation_revision"].is_null(){return None;}
            return Some(x);
        }
        "update"=>return object(v,"identifier:ref installed_version:?version latest_version:?version state:current|update_available|removed|pending|unavailable|blocked installation_revision:?revision",e),
        _=>{
            let s=v.as_str()?;
            match kind{
                "query"=>text(s,0,256,true),
                "summary"=>text(s,1,256,true),
                "tag"=>text(s,1,64,false),
                "label"=>text(s,1,80,false),
                "revision"=>text(s,1,256,false),
                "desc"=>text(s,0,4096,true),
                "md"=>s.len()<=256*1024 && text(s,0,256*1024,true),
                "message"=>text(s,0,2048,true),
                "key"=>s.len()<=1024 && text(s,1,1024,false),
                "path"=>path(s),
                "source"=>source(s),
                "ref"=>{
                    let (_,item)=reference(s)?;
                    if let Some(owner)=e{return Some(json!(format!("{}:{item}",owner.source_id)));}
                    true
                }
                "item"=>id(s,192,"._~-"),
                "version"=>id(s,64,"._+-"),
                "token"=>(16..=256).contains(&s.len())&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')),
                "name"=>valid_name(s),
                "action"=>matches!(s,"install"|"update"|"uninstall"),
                "managed"=>matches!(s,"not_installed"|"installed"|"removed"|"unmanaged_local"|"pending"|"unavailable"),
                "verdict"=>matches!(s,"safe"|"caution"|"dangerous"|"unknown"),
                "code"=>status(s).is_some(),
                _=>kind.contains('|')&&kind.split('|').any(|k|k==s),
            }
        }
    };
    pass.then(|| v.clone())
}
pub fn validate_request(method: &str, payload: &Value) -> Result<Value, CatalogError> {
    let invalid = || CatalogError::new("invalid_request", "Invalid catalog request.");
    let schema = request_schema(method).ok_or_else(invalid)?;
    if !payload.is_object() || !bounded(payload, 256 * 1024) {
        return Err(invalid());
    }
    let mut v = payload.clone();
    for field in schema.split_whitespace() {
        let key = field.split_once(':').ok_or_else(invalid)?.0;
        if v.get(key).is_none() {
            v[key] = match key {
                "limit" => json!(20),
                "query" => json!(""),
                "cursor" | "version" => Value::Null,
                _ => return Err(invalid()),
            };
        }
    }
    if v.as_object().map(|o| o.len()) != Some(schema.split_whitespace().count()) {
        return Err(invalid());
    }
    for field in schema.split_whitespace() {
        let (key, kind) = field.split_once(':').ok_or_else(invalid)?;
        if validate(kind, &v[key], None).is_none() {
            if kind == "item"
                || (kind == "ids" && v[key].as_array().is_some_and(|a| a.len() <= 100))
            {
                return Err(CatalogError::new(
                    "invalid_identifier",
                    "Invalid catalog item identifier.",
                ));
            }
            return Err(invalid());
        }
    }
    if method == "review" && v["action"] == "uninstall" && !v["version"].is_null() {
        return Err(invalid());
    }
    Ok(v)
}
fn review(v: &Value, e: Option<&Entry>) -> Option<Value> {
    let x=object(v,"review_id:?token action:action identifier:ref version:?version installation_revision:?revision target_relative_path:path
        summary:desc files:files preview_complete:bool scan:scan acknowledgements_required:acks policy_revision:?revision
        content_digest:?revision setup_guidance:guidance confirmable:bool review_token:?token expires_at_ms:?time",e)?;
    let required: HashSet<_> = x["scan"]["findings"]
        .as_array()?
        .iter()
        .filter(|f| f["acknowledgement_required"] == true)
        .filter_map(|f| f["id"].as_str())
        .collect();
    let actual: HashSet<_> = x["acknowledgements_required"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let policy = x["scan"]["policy"].as_str()?;
    if required != actual
        || (policy == "allow" && !required.is_empty())
        || (policy == "acknowledge" && required.is_empty())
    {
        return None;
    }
    let install = x["action"] == "install";
    if install && !x["installation_revision"].is_null() {
        return None;
    }
    if x["confirmable"] == true {
        if x["preview_complete"] != true
            || x["scan"]["complete"] != true
            || !matches!(policy, "allow" | "acknowledge")
            || [
                "review_id",
                "version",
                "policy_revision",
                "content_digest",
                "review_token",
                "expires_at_ms",
            ]
            .iter()
            .any(|k| x[*k].is_null())
            || x["review_id"] == x["review_token"]
            || (!install && x["installation_revision"].is_null())
        {
            return None;
        }
    } else if !x["review_token"].is_null() || !x["expires_at_ms"].is_null() {
        return None;
    }
    Some(x)
}
fn result_data(method: &str, v: &Value, e: Option<&Entry>) -> Option<Value> {
    match method {
        "availability" => object(
            v,
            "state:ready|hidden|sign_in_required|unavailable message:message",
            e,
        ),
        "search" | "installed" | "check" => {
            let kind = match method {
                "search" => "entry",
                "installed" => "installation",
                _ => "update",
            };
            Some(
                json!({"items":list(v.get("items")?,kind,100,None,e)?,"next_cursor":validate("?token",v.get("next_cursor")?,e)?}),
            )
        }
        "inspect" => object(
            v,
            "entry:entry skill_md:md files:files preview_complete:bool",
            e,
        ),
        "review" => review(v, e),
        "confirm" => {
            let x=object(v,"operation_id:token identifier:ref action:action state:pending|completed|failed|unknown outcome:?installed|updated|uninstalled|unchanged|refused managed_state:managed message:message installation_revision:?revision",e)?;
            let ok = match x["state"].as_str()? {
                "pending" | "unknown" => x["outcome"].is_null(),
                "failed" => x["outcome"] == "refused",
                _ => !x["outcome"].is_null() && x["outcome"] != "refused",
            };
            ok.then_some(x)
        }
        _ => None,
    }
}
pub fn validate_result(method: &str, v: &Value, e: Option<&Entry>) -> Result<Value, CatalogError> {
    let invalid = || CatalogError::new("invalid_response", "Invalid catalog provider response.");
    if request_schema(method).is_none() || !bounded(v, 8 * 1024 * 1024) {
        return Err(invalid());
    }
    if !v["ok"].as_bool().ok_or_else(invalid)? {
        let err = object(&v["error"], "code:code message:message", None).ok_or_else(invalid)?;
        let code = err["code"].as_str().ok_or_else(invalid)?;
        let message = if matches!(code, "provider_error" | "invalid_response") {
            "Catalog provider failed."
        } else {
            err["message"].as_str().ok_or_else(invalid)?
        };
        return Err(CatalogError::new(code, message));
    }
    result_data(method, &v["data"], e).ok_or_else(invalid)
}
crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
    }
}

pub const MAX_INT: u64 = 9007199254740991;

crate::native::inputs::required! {
    Data {
        acknowledgements_required,
        action,
        actions,
        confirmable,
        expires_at_ms,
        id,
        identifier,
        installation_revision,
        managed_state,
        outcome,
        preview_complete,
        provider,
        review_id,
        scan,
        state,
    }
    Envelope {
        ok,
    }
    Error {
        code,
        message,
    }
    Result {
        action,
        data,
        version,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        data ["data"],
    }
}

crate::native::inputs::assign! {
    Data {
        set_identifier ["identifier"],
        set_trust_level ["trust_level"] => "community",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_requests() {
        assert_eq!(
            validate_request("search", &json!({})).unwrap(),
            json!({"query":"","cursor":null,"limit":20})
        );
        assert!(validate_request("inspect", &json!({"context":{},"id":"a"})).is_err());
        assert!(validate_request(
            "review",
            &json!({"action":"uninstall","version":"1","id":"a"})
        )
        .is_err());
        assert_eq!(
            validate_request("check", &json!({"ids":["../"]}))
                .unwrap_err()
                .code,
            "invalid_identifier"
        );
        assert!(validate_request("confirm",&json!({"action":"install","id":"a","review_token":"abcdefghijklmnop","acknowledgements":["a","a"]})).is_err());
    }
    #[test]
    fn filter_fields() {
        let raw = json!({"ok":true,"data":{"state":"ready","message":"","extra":"omit"}});
        assert_eq!(
            validate_result("availability", &raw, None).unwrap(),
            json!({"state":"ready","message":""})
        );
        assert!(!path("folder/../x"));
        assert!(!path(&"あ".repeat(86)));
    }
}
