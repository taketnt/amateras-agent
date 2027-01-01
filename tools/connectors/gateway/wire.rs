use super::generated_wire::Field;
use serde_json::{Map, Value};
pub const CONNECTOR_FILE_MAX_BYTES: u64 = 100 * 1024 * 1024;
pub const TREE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const TREE_MAX_FILES: usize = 5000;
pub const SUPPORTED_DATA_USE: &[&str] = &["no_training", "zero_retention"];
pub const CONNECTORS_PATH: &str = "v1/connectors";
pub const CONNECTOR_SEARCH_PATH: &str = "v1/connectors/search";
pub const CONNECTOR_SCHEMAS_PATH: &str = "v1/connectors/schemas";
pub const CONNECTOR_EXECUTE_PATH: &str = "v1/connectors/execute";
pub const CONNECTOR_CONNECTIONS_PATH: &str = "v1/connectors/connections";
pub const CONNECTOR_ACCOUNTS_PATH: &str = "v1/connectors/accounts";
pub const CONNECTOR_FILE_UPLOAD_PATH: &str = "v1/connectors/files/upload";
pub const CONNECTOR_FILE_STAGE_PATH: &str = "v1/connectors/files/stage";

pub fn execute_error_family(code: &str, family: Option<&str>) -> Option<&'static str> {
    match family {
        Some("product") => return Some("product"),
        Some("backend") => return Some("backend"),
        _ => {}
    }
    match code {
        "TOOL_NOT_ALLOWED" => Some("product"),
        "CONNECTION_REQUIRED" => Some("product"),
        "CONNECTION_EXPIRED" => Some("product"),
        "ALIAS_REQUIRED" => Some("product"),
        "ALIAS_UNKNOWN" => Some("product"),
        "INVALID_ARGUMENTS" => Some("product"),
        "TOOL_NOT_FOUND" => Some("product"),
        "PROVIDER_ERROR" => Some("backend"),
        "PROVIDER_RATE_LIMITED" => Some("backend"),
        "PROVIDER_TIMEOUT" => Some("backend"),
        "POLICY_UNAVAILABLE" => Some("backend"),
        "GATEWAY_ERROR" => Some("backend"),
        "BACKEND_OFF" => Some("backend"),
        "DB_OUTCOME_UNKNOWN" => Some("backend"),
        "FEEDBACK_NOT_CONFIRMED" => Some("backend"),
        "FILE_NOT_ALLOWED" => Some("product"),
        "FILE_NOT_FOUND" => Some("product"),
        "FILE_TOO_LARGE" => Some("product"),
        "FILE_UPLOAD_FAILED" => Some("backend"),
        "FILE_EMPTY" => Some("product"),
        "FILE_CHANGED" => Some("product"),
        "FILE_TYPE_NOT_ALLOWED" => Some("product"),
        "TREE_TOO_LARGE" => Some("product"),
        "FILE_SECRET_DETECTED" => Some("product"),
        "FILE_CHECKSUM_MISMATCH" => Some("backend"),
        "PULL_TARGET_NOT_EMPTY" => Some("product"),
        "PULL_TARGET_NOT_ALLOWED" => Some("product"),
        "DOWNLOAD_FAILED" => Some("backend"),
        _ => None,
    }
}
pub fn status_proves_refusal(status: u16) -> bool {
    (400..500).contains(&status) && status != 409
}
pub fn failure_settles_call(code: &str, family: Option<&str>, status: Option<u16>) -> bool {
    if matches!(
        code,
        "PROVIDER_TIMEOUT"
            | "GATEWAY_ERROR"
            | "OUTCOME_UNKNOWN"
            | "IDEMPOTENCY_CONFLICT"
            | "DB_OUTCOME_UNKNOWN"
            | "FEEDBACK_NOT_CONFIRMED"
    ) {
        return false;
    }
    let resolved = execute_error_family(code, family);
    status.is_some_and(status_proves_refusal)
        || resolved == Some("product")
        || matches!(
            code,
            "PROVIDER_ERROR" | "PROVIDER_RATE_LIMITED" | "POLICY_UNAVAILABLE" | "BACKEND_OFF"
        )
        || (status.is_none() && resolved.is_none())
}

pub fn fields(model: &str) -> Option<&'static [Field]> {
    Some(match model {
        "ConnectorSchemasRequest" => &[("tools", "tools", "list[str]", "")],
        "ConnectorSchemasResponse" => &[
            ("schemas", "schemas", "dict[str, ConnectorToolSchema]", "{}"),
            ("not_found", "notFound", "list[str]", "[]"),
            ("suggestions", "suggestions", "dict[str, list[str]]", "{}"),
        ],
        "ConnectorFileUploadRequest" => &[
            ("toolkit", "toolkit", "str", ""),
            ("tool", "tool", "str", ""),
            ("filename", "filename", "str", ""),
            ("mimetype", "mimetype", "str", ""),
            ("size", "size", "int", ""),
        ],
        "ConnectorFileDescriptor" => &[
            ("name", "name", "str", ""),
            ("mimetype", "mimetype", "str", ""),
            ("s3key", "s3key", "str", ""),
        ],
        "ConnectorFileUploadResponse" => &[
            ("upload_url", "uploadUrl", "str", ""),
            ("headers", "headers", "dict[str, str]", "{}"),
            ("descriptor", "descriptor", "ConnectorFileDescriptor", ""),
            ("expires_at", "expiresAt", "str", ""),
        ],
        "StageEntry" => &[
            ("path", "path", "str", ""),
            ("size", "size", "int", ""),
            ("sha256", "sha256", "Sha256", ""),
            ("mimetype", "mimetype", "str", ""),
        ],
        "ConnectorFileStageRequest" => &[
            ("toolkit", "toolkit", "str", ""),
            ("tool", "tool", "str", ""),
            ("input", "input", "str", ""),
            ("mode", "mode", "FileMode", ""),
            ("files", "files", "list[StageEntry]", ""),
            ("total_bytes", "totalBytes", "int", ""),
        ],
        "StageUpload" => &[
            ("path", "path", "str", ""),
            ("sha256", "sha256", "Sha256", ""),
            ("upload_url", "uploadUrl", "str", ""),
            ("headers", "headers", "dict[str, str]", ""),
        ],
        "StagedTree" => &[
            ("kind", "kind", "=staged_tree", ""),
            ("stage_id", "stageId", "str", ""),
            ("manifest_sha256", "manifestSha256", "Sha256", ""),
        ],
        "ConnectorFileStageResponse" => &[
            ("stage_id", "stageId", "str", ""),
            ("expires_at", "expiresAt", "str", ""),
            ("uploads", "uploads", "list[StageUpload]", ""),
            ("present", "present", "list[Sha256]", ""),
            ("descriptor", "descriptor", "descriptor", ""),
            ("manifest_sha256", "manifestSha256", "Sha256", ""),
        ],
        "DeliveredFile" => &[
            ("name", "name", "str", ""),
            ("path", "path", "?str", "null"),
            ("mimetype", "mimetype", "str", ""),
            ("size", "size", "?int", "null"),
            ("sha256", "sha256", "?Sha256", "null"),
            ("url", "url", "str", ""),
            ("expires_at", "expiresAt", "?str", "null"),
        ],
        "ConnectorToolError" => &[
            ("code", "code", "str", ""),
            ("message", "message", "str", ""),
            ("connector", "connector", "?str", "null"),
            ("connect_url", "connectUrl", "?str", "null"),
            ("connection_id", "connectionId", "?str", "null"),
            ("hint", "hint", "?str", "null"),
            ("family", "family", "?str", "null"),
        ],
        "AccountChoiceDetails" => &[
            ("kind", "kind", "=account_choice", ""),
            ("accounts", "accounts", "list[nonempty]", ""),
        ],
        "ArtifactDetails" => &[
            ("kind", "kind", "=artifact", ""),
            ("head_version", "head_version", "?int", "null"),
            ("limit", "limit", "?str", "null"),
            ("retryable", "retryable", "?bool", "null"),
            ("agent_fixable", "agent_fixable", "?bool", "null"),
        ],
        "ConnectorExecuteFailure" => &[
            ("code", "code", "str", ""),
            ("message", "message", "str", ""),
            ("connector", "connector", "?str", "null"),
            ("connect_url", "connectUrl", "?str", "null"),
            ("connection_id", "connectionId", "?str", "null"),
            ("hint", "hint", "?str", "null"),
            ("family", "family", "?str", "null"),
            ("details", "details", "?ConnectorFailureDetails", "null"),
            ("request_id", "requestId", "?str", "null"),
        ],
        "ConnectorExecuteCall" => &[
            ("connector", "connector", "str", ""),
            ("tool", "tool", "str", ""),
            ("arguments", "arguments", "dict[str, Any]", "{}"),
        ],
        "ConnectorExecuteRequest" => &[
            ("tools", "tools", "list[ConnectorExecuteCall]", ""),
            ("return_to", "returnTo", "?ConnectorReturnTarget", "null"),
            ("op", "op", "?str", "null"),
        ],
        "ConnectorExecuteSingleRequest" => &[
            ("call", "call", "ConnectorExecuteCall", ""),
            ("return_to", "returnTo", "?ConnectorReturnTarget", "null"),
            ("op", "op", "?str", "null"),
        ],
        "ConnectorDataUse" => &[("requires", "requires", "list[str]", "")],
        "ConnectorExecuteSingleResult" => &[
            ("connector", "connector", "str", "\"\""),
            ("tool", "tool", "str", "\"\""),
            ("data", "data", "Any", "null"),
            ("account", "account", "?str", "null"),
            ("data_use", "dataUse", "?ConnectorDataUse", "null"),
            ("untrusted", "untrusted", "StrictBool", "false"),
            ("files", "files", "?list[DeliveredFile]", "null"),
        ],
        "ConnectorExecuteSingleResponse" => {
            &[("result", "result", "ConnectorExecuteSingleResult", "")]
        }
        "ConnectorExecuteResult" => &[
            ("connector", "connector", "str", "\"\""),
            ("tool", "tool", "str", "\"\""),
            ("data", "data", "Any", "null"),
            ("account", "account", "?str", "null"),
            ("data_use", "dataUse", "?ConnectorDataUse", "null"),
            ("untrusted", "untrusted", "StrictBool", "false"),
            ("files", "files", "?list[DeliveredFile]", "null"),
            ("index", "index", "int", "0"),
            ("error", "error", "?ConnectorToolError", "null"),
        ],
        "ConnectorExecuteResponse" => &[
            ("results", "results", "list[ConnectorExecuteResult]", "[]"),
            ("success_count", "successCount", "int", "0"),
            ("error_count", "errorCount", "int", "0"),
            ("total_count", "totalCount", "int", "0"),
        ],
        "ConnectorConnectionsRequest" => &[
            ("connectors", "connectors", "list[str]", ""),
            ("reinitiate", "reinitiate", "bool", "false"),
            ("alias", "alias", "?str", "null"),
            ("connection_id", "connectionId", "?str", "null"),
            ("return_to", "returnTo", "?ConnectorReturnTarget", "null"),
            ("op", "op", "?str", "null"),
            ("initiator", "initiator", "?ConnectorInitiator", "null"),
        ],
        "ConnectorConnectionResult" => &[
            ("connector", "connector", "str", ""),
            ("status", "status", "=active|initiated|failed", ""),
            ("connect_url", "connectUrl", "?str", "null"),
            ("connection_id", "connectionId", "?str", "null"),
            ("alias", "alias", "?str", "null"),
            ("instruction", "instruction", "?str", "null"),
            ("status_reason", "statusReason", "?str", "null"),
            ("reinitiated", "reinitiated", "bool", "false"),
        ],
        "ConnectorListItem" => &[
            ("connector", "connector", "str", ""),
            ("enabled", "enabled", "bool", "true"),
            ("connected", "connected", "bool", "false"),
            (
                "connection_status",
                "connectionStatus",
                "?ConnectionStatus",
                "null",
            ),
            ("status_reason", "statusReason", "?str", "null"),
            ("gateway_disabled_tools", "disabledTools", "list[str]", "[]"),
        ],
        "ConnectorListResponse" => &[
            ("items", "items", "list[ConnectorListItem]", ""),
            ("next_cursor", "nextCursor", "?str", "null"),
        ],
        "ConnectorAccount" => &[
            ("connection_id", "connectionId", "str", ""),
            ("connector", "connector", "str", ""),
            ("status", "status", "ConnectionStatus", ""),
            ("status_reason", "statusReason", "?str", "null"),
            ("label", "label", "str", ""),
            ("alias", "alias", "?str", "null"),
            ("active", "active", "bool", ""),
            ("disabled", "disabled", "bool", "false"),
            ("created_at", "createdAt", "str", ""),
            ("updated_at", "updatedAt", "str", ""),
        ],
        "ConnectorAccountsResponse" => &[("accounts", "accounts", "list[ConnectorAccount]", "")],
        "RemovedConnectorAccount" => &[
            ("connection_id", "connectionId", "str", ""),
            ("connector", "connector", "str", ""),
            ("status", "status", "=removed", ""),
        ],
        "ConnectorConnectionsSummary" => &[
            ("total", "total", "int", "0"),
            ("active", "active", "int", "0"),
            ("initiated", "initiated", "int", "0"),
            ("failed", "failed", "int", "0"),
        ],
        "ConnectorConnectionsResponse" => &[
            (
                "results",
                "results",
                "list[ConnectorConnectionResult]",
                "[]",
            ),
            ("summary", "summary", "ConnectorConnectionsSummary", "{}"),
        ],
        _ => return super::generated_wire::fields(model),
    })
}

pub fn sha256_string(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn shape(t: &str, v: &Value, aliases: bool) -> Result<Value, &'static str> {
    if let Some(inner) = t.strip_prefix('?') {
        return if v.is_null() {
            Ok(Value::Null)
        } else {
            shape(inner, v, aliases)
        };
    }
    if let Some(inner) = t.strip_prefix("list[").and_then(|x| x.strip_suffix(']')) {
        return v
            .as_array()
            .ok_or("Expected list")?
            .iter()
            .map(|x| shape(inner, x, aliases))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    if let Some(inner) = t
        .strip_prefix("dict[str, ")
        .and_then(|x| x.strip_suffix(']'))
    {
        let mut m = Map::new();
        for (k, x) in v.as_object().ok_or("Expected object")? {
            m.insert(k.clone(), shape(inner, x, aliases)?);
        }
        return Ok(Value::Object(m));
    }
    let ok = match t {
        "Any" => true,
        "str" => v.is_string(),
        "bool" | "StrictBool" => v.is_boolean(),
        "int" => v.is_i64() || v.is_u64(),
        "nonempty" => v.as_str().is_some_and(|s| !s.is_empty()),
        "Sha256" => v.as_str().is_some_and(sha256_string),
        "status_or_name" if v.is_string() => true,
        "status_or_name" => return normalize("ConnectorConnectionStatus", v, aliases),
        "descriptor" => {
            return shape(
                if v.is_array() {
                    "list[ConnectorFileDescriptor]"
                } else if v["kind"] == "staged_tree" {
                    "StagedTree"
                } else {
                    "ConnectorFileDescriptor"
                },
                v,
                aliases,
            )
        }
        "FileMode" => matches!(v.as_str(), Some("file" | "directory")),
        "ConnectorFailureDetails" => {
            return match v["kind"].as_str() {
                Some("artifact") => normalize("ArtifactDetails", v, aliases),
                Some("account_choice") => normalize("AccountChoiceDetails", v, aliases),
                Some(_) => Ok(Value::Null),
                None => Err("Missing details kind"),
            }
        }
        "ConnectionStatus" => matches!(
            v.as_str(),
            Some("pending" | "active" | "failed" | "expired" | "revoked" | "inactive")
        ),
        "ConnectorInitiator" => matches!(
            v.as_str(),
            Some("agent_tool" | "desktop_page" | "card_retry")
        ),
        "ConnectorReturnTarget" => matches!(
            v.as_str(),
            Some("hermes-desktop" | "hermes-desktop-dev" | "portal")
        ),
        _ if t.starts_with('=') => t[1..].split('|').any(|s| v == s),
        _ => return normalize(t, v, aliases),
    };
    if ok {
        Ok(v.clone())
    } else {
        Err("Invalid connector field type")
    }
}
/// Strict JSON, ignores unknown keys. Never treats a wire URL as permission to access it.
pub fn normalize(model: &str, v: &Value, aliases: bool) -> Result<Value, &'static str> {
    if !v.is_object() {
        return Err("Expected connector object");
    }
    let mut out = Map::new();
    for &(key, alias, kind, default) in fields(model).ok_or("Unknown model")? {
        let source = v.get(alias).or_else(|| v.get(key));
        let fallback;
        let value = if let Some(value) = source {
            value
        } else {
            fallback =
                serde_json::from_str::<Value>(default).map_err(|_| "Missing required field")?;
            &fallback
        };
        let len = value.as_array().map_or(0, Vec::len);
        let n = value.as_str().map_or(0, |s| s.chars().count());
        let valid = match (model, key) {
            ("ConnectorSearchResult", "use_case") => source.is_none() || !value.is_null(),
            ("StageEntry", "size") => value
                .as_u64()
                .is_some_and(|x| x <= CONNECTOR_FILE_MAX_BYTES),
            ("StageEntry", "mimetype") => (1..=255).contains(&n),
            ("ConnectorFileStageRequest", "input") => {
                value.as_str().is_some_and(|s| s.starts_with('/'))
            }
            ("ConnectorFileStageRequest", "files") => (1..=TREE_MAX_FILES).contains(&len),
            ("ConnectorFileStageRequest", "total_bytes") => {
                value.as_u64().is_some_and(|x| x <= TREE_MAX_BYTES)
            }
            ("ConnectorFileStageResponse", "uploads" | "present")
            | ("ConnectorExecuteSingleResult" | "ConnectorExecuteResult", "files") => {
                len <= TREE_MAX_FILES
            }
            ("DeliveredFile", "name") | ("ConnectorAccount", "label") => n > 0,
            ("DeliveredFile", "size") => value.is_null() || value.is_u64(),
            ("AccountChoiceDetails", "accounts") => len > 0,
            ("ArtifactDetails", "head_version") => {
                value.is_null() || value.as_u64().is_some_and(|x| x > 0)
            }
            (_, "op") => value.is_null() || (1..=128).contains(&n),
            _ => true,
        };
        if !valid {
            return Err("Invalid connector field bounds");
        }
        let mut field = shape(kind, value, aliases)?;
        if key == "details"
            && ((field["kind"] == "account_choice"
                && !matches!(v["code"].as_str(), Some("ALIAS_REQUIRED" | "ALIAS_UNKNOWN")))
                || (!field["head_version"].is_null() && v["code"] != "STALE_BASE")
                || (!field["limit"].is_null() && v["code"] != "QUOTA_EXCEEDED"))
        {
            field = Value::Null;
        }
        out.insert((if aliases { alias } else { key }).into(), field);
    }
    Ok(Value::Object(out))
}
crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        kind,
    }
}

crate::native::inputs::required! {
    Value {
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn check_presence_and_outcomes() {
        assert!(normalize("ConnectorSearchResult", &json!({"index":0}), false).is_ok());
        assert!(normalize(
            "ConnectorSearchResult",
            &json!({"index":0,"useCase":null}),
            false
        )
        .is_err());
        assert!(!failure_settles_call(
            "PROVIDER_TIMEOUT",
            Some("product"),
            Some(400)
        ));
        assert!(failure_settles_call("PROVIDER_ERROR", None, Some(502)));
        assert!(!status_proves_refusal(409));
        assert_eq!(
            normalize(
                "ConnectorExecuteFailure",
                &json!({"code":"X","message":"","details":{"kind":"future"}}),
                false
            )
            .unwrap()["details"],
            Value::Null
        );
    }
}
