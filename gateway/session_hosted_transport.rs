//! Private transport framing. Endpoint discovery and peer verification belong to the host.
use super::{
    hosted_room_attachments::{
        decode_content_base64, encode_content_base64, HostedRoomAttachmentStore,
    },
    session_contract::{AuthorityRefusal, SessionActor},
    session_controls::{denied, fields, invalid, text, ControlResult},
    session_hosted_attachments::{attested_submission_payload, check_item, manifest},
    session_hosted_service::fault,
};
use crate::persistence::{
    authority::admissions::AdmissionRecord, gateway::hosted_rooms::HostedRoomRepository,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;
pub const OPERATIONS: &[&str] = &[
    "resolve_exact",
    "create",
    "resume",
    "submit",
    "history",
    "results",
    "info",
    "interrupt",
    "discard",
    "approve",
    "withdraw",
];
const CHUNK: usize = 360 * 1024;
pub fn owner_request(
    home: &Path,
    verb: &str,
    mut params: Value,
    exchange: impl FnOnce(&Path, &[u8]) -> ControlResult<Vec<u8>>,
) -> ControlResult {
    if !matches!(verb, "hosted-attest" | "hosted-producer")
        || !home.is_absolute()
        || home.canonicalize().ok().as_deref() != Some(home)
        || !params.is_object()
    {
        return Err(denied());
    }
    params["profile_id"] = json!(home);
    let mut data = serde_json::to_vec(&json!({"protocol":1,"id":1,"verb":verb,"params":params}))
        .map_err(|_| invalid())?;
    data.push(b'\n');
    if data.len() > 65536 {
        return Err(AuthorityRefusal::new("request_too_large"));
    }
    let raw = exchange(home, &data)?;
    let draining = || AuthorityRefusal::new("runtime_draining");
    let reply: Value = serde_json::from_slice(&raw).map_err(|_| draining())?;
    if reply["protocol"] != 1 || reply["id"] != 1 {
        return Err(draining());
    }
    if reply["ok"] != true {
        let reason = reply["error"]
            .as_str()
            .unwrap_or_default()
            .rsplit(": ")
            .next()
            .unwrap_or_default();
        return Err(match reason {
            "permission_denied" | "profile_mismatch" | "invalid_params" | "unknown_execution"
            | "stale_generation" | "admission_conflict" | "stale_hosted_task"
            | "response_too_large" | "request_too_large" => AuthorityRefusal::new(reason),
            _ => draining(),
        });
    }
    reply.get("result").cloned().ok_or_else(draining)
}
pub fn source_attachment_chunk(
    store: &HostedRoomAttachmentStore<'_>,
    member: &str,
    room: &str,
    files: &Value,
    p: &Value,
) -> ControlResult {
    let index = p["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(denied)?;
    let files = manifest(files)?;
    let item = files.get(index).ok_or_else(denied)?;
    let offset = p["offset"]
        .as_u64()
        .filter(|n| *n < item["size"].as_u64().unwrap_or_default())
        .ok_or_else(denied)?;
    let saved = store
        .read_range(
            room,
            text(&item["attachment_id"])?,
            member,
            text(&item["event_id"])?,
            offset as i64,
            CHUNK as i64,
        )
        .map_err(fault)?;
    let meta = Value::Object(saved.attachment);
    check_item(item, &meta)?;
    Ok(json!({"data_base64":encode_content_base64(&saved.data),"sha256":meta["sha256"]}))
}
pub fn source_attachment_digests(
    store: &HostedRoomAttachmentStore<'_>,
    member: &str,
    room: &str,
    files: &Value,
) -> ControlResult {
    let mut hashes = vec![];
    for item in manifest(files)? {
        let saved = Value::Object(
            store
                .describe(
                    room,
                    text(&item["attachment_id"])?,
                    member,
                    text(&item["event_id"])?,
                )
                .map_err(fault)?,
        );
        check_item(&item, &saved)?;
        hashes.push(saved["sha256"].clone())
    }
    Ok(Value::Array(hashes))
}
pub fn attachment_data(
    attested: &Value,
    p: &Value,
    mut fetch: impl FnMut(&Value) -> ControlResult,
) -> ControlResult<Vec<(Value, Vec<u8>)>> {
    let files = manifest(&attested["attachments"])?;
    let hashes = attested["attachment_digests"]
        .as_array()
        .filter(|v| v.len() == files.len())
        .ok_or_else(denied)?;
    let prompt_hash = format!(
        "{:x}",
        Sha256::digest(text(&attested["prompt"])?.as_bytes())
    );
    let mut out = vec![];
    for (index, item) in files.into_iter().enumerate() {
        let size = item["size"].as_u64().ok_or_else(invalid)? as usize;
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let chunk = fetch(
                &json!({"task":p["task"],"execution_generation":p["execution_generation"],"prompt_sha256":prompt_hash,
                "attachments":attested["attachments"],"index":index,"offset":bytes.len()}),
            )?;
            if chunk["owner"] != attested["owner"]
                || chunk["target_home"] != attested["target_home"]
                || chunk["sha256"] != hashes[index]
            {
                return Err(denied());
            }
            let raw = decode_content_base64(text(&chunk["data_base64"])?).map_err(|_| denied())?;
            if raw.len() != CHUNK.min(size - bytes.len()) {
                return Err(denied());
            }
            bytes.extend(raw);
        }
        if hashes[index] != format!("{:x}", Sha256::digest(&bytes)) {
            return Err(denied());
        }
        out.push((item, bytes));
    }
    Ok(out)
}
pub(super) fn compact(value: &Value) -> String {
    let mut out = String::new();
    for unit in value.to_string().encode_utf16() {
        if unit < 127 {
            out.push(unit as u8 as char)
        } else {
            out.push_str(&format!("\\u{unit:04x}"))
        }
    }
    out
}
pub fn principal(profile: &str, binding: &Value) -> ControlResult<SessionActor> {
    let source = text(&binding["source_home"])?;
    if !Path::new(source).is_absolute() || binding["target_home"] != profile {
        return Err(denied());
    }
    let ident = compact(&json!([source, text(&binding["owner"])?]));
    Ok(SessionActor {
        subject: format!("hosted-owner:{:x}", Sha256::digest(ident)),
        profile_id: profile.into(),
        capabilities: [
            "session:create",
            "session:read",
            "session:submit",
            "session:control",
            "session:approve",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        transport_id: "hosted-owner-transport".into(),
    })
}
pub fn bind_transport(
    store: &impl HostedRoomRepository,
    epoch: i64,
    profile: &str,
    name: &str,
    binding: &Value,
) -> ControlResult<super::session_hosted_rpc::HostedRoomAuthorityRpc> {
    let selector = &binding["selector"];
    fields(selector, &["room_id", "member_id", "profile"])?;
    if selector["profile"] != name {
        return Err(denied());
    }
    let actor = principal(profile, binding)?;
    let rpc = super::session_hosted_rpc::HostedRoomAuthorityRpc::new(
        text(&selector["room_id"])?,
        text(&selector["member_id"])?,
        name,
        actor,
    )?;
    store
        .bind_transport(epoch, &rpc.target.session_id, &compact(binding))
        .map_err(fault)?;
    Ok(rpc)
}
pub fn check_remote_hosted_admission(
    store: &impl HostedRoomRepository,
    profile: &str,
    row: &AdmissionRecord,
    root: &Path,
    attest: impl FnOnce(&Value, &Value) -> ControlResult,
) -> ControlResult<bool> {
    let Some(raw) = store
        .transport_binding(&row.target_session_id)
        .map_err(fault)?
    else {
        return Ok(false);
    };
    let binding: Value = serde_json::from_str(&raw).map_err(|_| denied())?;
    if principal(profile, &binding)?.subject != row.principal_id {
        return Err(denied());
    }
    let (task, generation) = super::session_hosted_rpc::parse_request(
        &row.request_id,
        text(&binding["selector"]["room_id"])?,
    )?;
    let a = attest(
        &binding,
        &json!({"task":task,"execution_generation":generation,"_target_home":profile}),
    )?;
    if a["owner"] != binding["owner"] || a["target_home"] != profile {
        return Err(denied());
    }
    if a["retired"] == true {
        return Err(AuthorityRefusal::new("admission_conflict"));
    }
    let payload = attested_submission_payload(
        root,
        text(&a["prompt"])?,
        &a["attachments"],
        &a["attachment_digests"],
        true,
    )?;
    if payload.as_object() != Some(&row.payload) {
        return Err(denied());
    }
    Ok(true)
}
