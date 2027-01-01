use super::{
    client::ConnectorClient,
    downloads::{save_outputs, Destination},
    errors::{GatewayResult, ToolGatewayError as Error},
    file_schema::{model_schema, walk_file_inputs, FileInput},
    file_storage::{check_scope, entries, stage, FileHost},
    merge::{CallTrace, PlannedCall, UNANSWERED_SEND},
    wire::{execute_error_family, CONNECTOR_FILE_MAX_BYTES, TREE_MAX_BYTES, TREE_MAX_FILES},
};
use serde_json::{json, Value};

pub fn model_parameters(schema: &Value, downloadable: Option<bool>, device: bool) -> Value {
    if !schema.is_object() {
        return json!({});
    }
    let mut params = model_schema(schema);
    let has_target = schema["properties"].get("pull_to").is_some();
    let add = downloadable == Some(true) && !has_target;
    let device = device
        && schema["properties"].get("device").is_none()
        && (add || has_target || params != *schema);
    if (add || device) && !params["properties"].is_object() {
        params["properties"] = json!({});
    }
    if add {
        params["properties"]["pull_to"] = json!({"type":"string","description":"Save the returned files in this directory without overwriting files."});
    }
    if device {
        params["properties"]["device"] = json!({"type":"string","enum":["agent","user"],"description":"Use agent files by default, or user for files on the connected computer. For downloads specify pull_to."});
    }
    params
}
fn denied() -> Error {
    Error::refuse("FILE_NOT_ALLOWED", "Choose a permitted local file path.")
}
fn matches_type(pattern: &str, mime: &str) -> bool {
    let b = mime.as_bytes();
    let p = pattern.as_bytes();
    let (mut i, mut j, mut star, mut retry) = (0usize, 0usize, None, 0usize);
    while i < b.len() {
        if j < p.len() && p[j] == b'*' {
            star = Some(j);
            j += 1;
            retry = i;
        } else if j < p.len() && (p[j] == b'?' || p[j] == b[i]) {
            i += 1;
            j += 1;
        } else if let Some(k) = star {
            retry += 1;
            i = retry;
            j = k + 1;
        } else {
            return false;
        }
    }
    p[j..].iter().all(|c| *c == b'*')
}
fn request(plan: &PlannedCall, field: &FileInput, files: &[Value]) -> GatewayResult<Value> {
    let c = &field.constraints;
    let total = files.iter().filter_map(|f| f["size"].as_u64()).sum::<u64>();
    let limit = |key: &str, max: u64| c.get(key).map_or(max, |v| v.as_u64().unwrap_or(0).min(max));
    if files.len() as u64 > limit("maxFiles", TREE_MAX_FILES as u64)
        || total > limit("maxBytes", TREE_MAX_BYTES)
    {
        return Err(Error::refuse("TREE_TOO_LARGE", "Files exceed tool limits."));
    }
    for item in files {
        if item["size"].as_u64().ok_or_else(denied)?
            > limit("maxFileBytes", CONNECTOR_FILE_MAX_BYTES)
        {
            return Err(Error::refuse("FILE_TOO_LARGE", "File exceeds tool limit."));
        }
        if !c["types"].is_null() {
            let types = c["types"].as_array().ok_or_else(denied)?;
            if !types.is_empty()
                && !types
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|p| matches_type(p, item["mimetype"].as_str().unwrap_or("")))
            {
                return Err(Error::refuse(
                    "FILE_TYPE_NOT_ALLOWED",
                    "This file type is not accepted.",
                ));
            }
        }
    }
    Ok(
        json!({"toolkit":plan.connector.to_lowercase(),"tool":plan.tool,"mode":field.mode,"input":field.pointer,"files":files,"totalBytes":total}),
    )
}
pub struct PreparedCall {
    pub plan: PlannedCall,
    pub target: Option<Destination>,
    pub device: String,
    pub skipped: Vec<String>,
    pub staged: bool,
}
pub fn prepare(
    host: &mut dyn FileHost,
    scope: &str,
    plan: &PlannedCall,
    row: &Value,
) -> GatewayResult<PreparedCall> {
    let schema = &row["input_schema"];
    if !schema.is_object() || !plan.arguments.is_object() {
        return Err(denied());
    }
    let mut args = plan.arguments.clone();
    let props = &schema["properties"];
    let device = if props.get("device").is_none() {
        args.as_object_mut()
            .ok_or_else(denied)?
            .remove("device")
            .unwrap_or(json!("agent"))
    } else {
        json!("agent")
    };
    let device = device
        .as_str()
        .filter(|d| matches!(*d, "agent" | "user"))
        .ok_or_else(denied)?;
    let mut fields = walk_file_inputs(schema, &args).map_err(|_| denied())?;
    let native = fields.iter().any(|f| f.kind == "download");
    if props.get("pull_to").is_none() && args.get("pull_to").is_some() {
        if row["file_downloadable"] != true {
            return Err(Error::refuse(
                "PULL_TARGET_NOT_ALLOWED",
                "Tool has no declared download.",
            ));
        }
        fields.push(FileInput {
            pointer: "/pull_to".into(),
            kind: "download",
            mode: "file",
            value: args["pull_to"].clone(),
            constraints: json!({}),
        });
    }
    if device == "user" && fields.is_empty() {
        return Err(denied());
    }
    let mut target = None;
    for f in &fields {
        let path = f
            .value
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
            .ok_or_else(denied)?;
        if f.kind == "download" {
            if target.is_some() {
                return Err(Error::refuse(
                    "PULL_TARGET_NOT_ALLOWED",
                    "Choose one download destination.",
                ));
            }
            let (pointer, segment) = f.pointer.rsplit_once('/').ok_or_else(denied)?;
            let parent = args.pointer_mut(pointer).ok_or_else(denied)?;
            if let Some(m) = parent.as_object_mut() {
                m.remove(&segment.replace("~1", "/").replace("~0", "~"))
                    .ok_or_else(denied)?;
            } else {
                *args.pointer_mut(&f.pointer).ok_or_else(denied)? = Value::Null;
            }
            target = Some(Destination {
                path: path.into(),
                mode: f.mode.into(),
            });
        }
    }
    if native {
        args["materialize"] = json!(true);
    }
    let mut sources = vec![];
    let mut skipped = vec![];
    if !fields.is_empty() {
        check_scope(host, scope)?;
        if !host.approve_files(
            scope,
            &json!({"action":"prepare","tool":plan.name,"arguments":plan.arguments}),
        ) {
            return Err(denied());
        }
        check_scope(host, scope)?;
        if let Some(d) = &target {
            host.preflight(scope, device, Some(&d.path), &d.mode, &[], 0)?;
        }
    }
    for f in fields.iter().filter(|f| f.kind == "upload") {
        let path = f.value.as_str().ok_or_else(denied)?;
        check_scope(host, scope)?;
        let scan = host.scan(scope, device, path, f.mode)?;
        let files = entries(&scan, host)?;
        skipped.extend(
            scan["skipped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(50usize.saturating_sub(skipped.len()))
                .map(str::to_owned),
        );
        sources.push((f, path, request(plan, f, &files)?));
    }
    let staged = !sources.is_empty();
    for (i, (field, path, req)) in sources.into_iter().enumerate() {
        let slot = args.pointer_mut(&field.pointer).ok_or_else(denied)?;
        *slot = stage(host, scope, &req, device, path).map_err(|e| {
            if i > 0 {
                e.mark_after_gateway_answer()
            } else {
                e
            }
        })?;
    }
    Ok(PreparedCall {
        plan: PlannedCall {
            arguments: args,
            ..plan.clone()
        },
        target,
        device: device.into(),
        skipped,
        staged,
    })
}
pub fn failure(e: &Error) -> Value {
    json!({"data":null,"error":{"code":e.code,"message":e.message,"family":execute_error_family(&e.code,None).unwrap_or("backend")}})
}
pub fn execute_with_files(
    client: &mut ConnectorClient<'_>,
    host: &mut dyn FileHost,
    plan: &PlannedCall,
    row: &Value,
    trace: &mut CallTrace,
    stamp: &str,
) -> Value {
    if !client.available()
        || !client.config.connector_allowed(&plan.connector)
        || row["connector"]
            .as_str()
            .is_none_or(|s| !s.eq_ignore_ascii_case(&plan.connector))
    {
        return failure(&Error::refuse("TOOL_NOT_ALLOWED", "Connector unavailable."));
    }
    let call = match prepare(host, client.scope(), plan, row) {
        Ok(v) => v,
        Err(e) => {
            if !e.carries_gateway_answer() {
                trace.account_unreported = Some(UNANSWERED_SEND.into());
            }
            return failure(&e);
        }
    };
    trace.staging_answered = call.staged;
    let result = client.execute(&call.plan, trace);
    match save_outputs(
        host,
        client.scope(),
        &call.device,
        result,
        call.target.as_ref(),
        stamp,
    ) {
        Ok(mut v) => {
            if !call.skipped.is_empty() && v["data"].is_object() {
                v["data"]["skipped"] = json!(call.skipped);
            }
            v
        }
        Err(e) => {
            let mut v = failure(&e);
            v["error"]["hint"] = json!(
                "The call already ran. Only saving the output failed. Do not repeat the call."
            );
            v
        }
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct FileSchema {
        schema: serde_json::Map<String, serde_json::Value>,
        downloadable: Option<bool>,
        expires: f64,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        file_downloadable,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Limits {
        types,
    }
    Schema {
        properties || {},
    }
}

crate::native::inputs::required! {
    Args {
        pull_to,
    }
    Failed {
        error,
    }
    Found {
        not_found,
        schemas,
    }
    Limits {
        types,
    }
    Result {
        error,
        files,
        skipped,
    }
    Row {
        input_schema,
    }
    Saved {
        data,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        pull_to ["pull_to"],
    }
    Properties {
        pull_to ["pull_to"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Saved {
        data,
    }
}

crate::native::inputs::edits! {
    Args {
        pop_device remove ["device"] => "agent",
    }
    Error {
        setdefault_details insert ["details"] => {},
    }
    Params {
        setdefault_properties insert ["properties"] => {},
    }
}

crate::native::inputs::assign! {
    Args {
        set_materialize ["materialize"] => true,
    }
    Error {
        set_details ["details"],
        set_hint ["hint"] => "Pass a permitted local file path.",
    }
    Saved {
        set_data ["data"],
    }
}

crate::native::inputs::checks! {
    Limits {
        has_types ["types"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_native_keys() {
        let schema =
            json!({"properties":{"pull_to":{"type":"boolean"},"device":{"type":"number"}}});
        assert_eq!(model_parameters(&schema, Some(true), true), schema);
        assert!(matches_type("image/*", "image/png"));
        assert!(!matches_type("image/*", "text/plain"));
    }
}
