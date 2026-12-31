//! Room attachments are bound to a member and source event.
use super::{
    hosted_room_attachments::{
        decode_content_base64, encode_content_base64, validate_mime_and_kind,
        HostedRoomAttachmentStore,
    },
    hosted_room_driver::validate_bound_task_manifest,
    session_contract::SessionActor,
    session_controls::{denied, invalid, text, ControlResult},
    session_hosted_service::{fault, CanonicalHostedRoomService},
    session_ingress_media::{private_dir, publish, restore_native_media, ATTACHMENT_LIMIT},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn upload(
    service: &CanonicalHostedRoomService<'_>,
    actor: &SessionActor,
    p: &Value,
) -> ControlResult {
    let room = text(&p["room_id"])?;
    service.authorize_room(actor, room, "session:submit")?;
    let bytes = decode_content_base64(text(&p["data_base64"])?).map_err(|_| invalid())?;
    service
        .attachments()
        .put(
            room,
            text(&p["upload_id"])?,
            text(&p["kind"])?,
            text(&p["name"])?,
            text(&p["mime"])?,
            &bytes,
        )
        .map(Value::Object)
        .map_err(fault)
}
pub fn download(
    service: &CanonicalHostedRoomService<'_>,
    actor: &SessionActor,
    p: &Value,
) -> ControlResult {
    let room = text(&p["room_id"])?;
    let state = service.authorize_room(actor, room, "session:read")?;
    let saved = service
        .attachments()
        .read_viewer(
            room,
            text(&p["attachment_id"])?,
            None,
            Some(text(&p["event_id"])?),
            service.gateway,
            state["authority_epoch"].as_i64().ok_or_else(denied)?,
        )
        .map_err(fault)?;
    let mut out = Value::Object(saved.attachment);
    out["data_base64"] = json!(encode_content_base64(&saved.data));
    Ok(out)
}
pub fn append_user_event(
    service: &CanonicalHostedRoomService<'_>,
    actor: &SessionActor,
    room: &str,
    event: &str,
    payload: &Value,
    now: f64,
) -> ControlResult {
    let state = service.authorize_room(actor, room, "session:submit")?;
    let epoch = state["authority_epoch"].as_i64().ok_or_else(denied)?;
    let store = service.attachments();
    store.prepare().map_err(fault)?;
    let mut transitioned = vec![];
    if let Some(manifest) = payload
        .get("attachments")
        .filter(|m| !m.as_array().is_some_and(Vec::is_empty))
    {
        let members = state["members"]
            .as_array()
            .ok_or_else(denied)?
            .iter()
            .map(|m| text(&m["member_id"]).map(str::to_owned))
            .collect::<ControlResult<Vec<_>>>()?;
        transitioned = store
            .commit_message_with_receipt(room, event, manifest, &members, true, None, true)
            .map_err(fault)?
            .1;
    }
    match service.rooms.append_event(
        room,
        event,
        "message.user",
        &json!({"kind":"user","id":"desktop"}),
        payload,
        service.gateway,
        epoch,
        None,
        false,
        now,
    ) {
        Ok(v) => Ok(Value::Object(v)),
        Err(e) => {
            if !transitioned.is_empty() {
                store
                    .abort_message_commit(room, event, &transitioned)
                    .map_err(fault)?;
            }
            Err(fault(e))
        }
    }
}
pub(super) fn manifest(v: &Value) -> ControlResult<Vec<Value>> {
    if v.is_null() || v.as_array().is_some_and(Vec::is_empty) {
        return Ok(vec![]);
    }
    validate_bound_task_manifest(v).map_err(|_| invalid())
}
pub(super) fn check_item(item: &Value, saved: &Value) -> ControlResult<()> {
    if ["kind", "name", "mime", "size"]
        .iter()
        .any(|&k| saved[k] != item[k])
    {
        return Err(denied());
    }
    Ok(())
}
fn image(item: &Value) -> bool {
    matches!(
        item["mime"].as_str(),
        Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
    )
}
fn reference(root: &Path, item: &Value, digest: &str) -> ControlResult {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(denied());
    }
    let name = text(&item["name"])?;
    if Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name)
        || name.contains(['\\', '\n', '\r', '\0'])
    {
        return Err(invalid());
    }
    let name = if image(item) {
        match Path::new(name).extension().and_then(|s| s.to_str()) {
            Some(ext) => format!("{digest}.{ext}"),
            None => digest.into(),
        }
    } else {
        name.into()
    };
    Ok(json!({"path":root.join(digest).join(name),"sha256":digest,"size":item["size"]}))
}
pub fn attested_submission_payload(
    root: &Path,
    prompt: &str,
    attachments: &Value,
    digests: &Value,
    verify: bool,
) -> ControlResult {
    let items = manifest(attachments)?;
    if items.is_empty() {
        return Ok(json!({"text":prompt}));
    }
    let hashes = digests
        .as_array()
        .filter(|a| a.len() == items.len())
        .ok_or_else(denied)?;
    let mut message = prompt.to_owned();
    let (mut media, mut types) = (vec![], vec![]);
    for (item, h) in items.iter().zip(hashes) {
        let r = reference(root, item, text(h)?)?;
        if verify {
            restore_native_media(root, std::slice::from_ref(&r))?;
        }
        if image(item) {
            media.push(r);
            types.push(item["mime"].clone());
        } else {
            message.push_str(&format!(
                "\n[Shared attachment] file: {}\n",
                text(&r["path"])?
            ));
        }
    }
    if media.len() > ATTACHMENT_LIMIT {
        return Err(invalid());
    }
    let mut out = json!({"text":message});
    if !media.is_empty() {
        out["attachments_v1"] = json!({"media":media,"media_types":types})
    }
    Ok(out)
}
#[allow(clippy::too_many_arguments)]
pub fn committed_submission_payload(
    root: &Path,
    store: &HostedRoomAttachmentStore<'_>,
    room: &str,
    member: &str,
    prompt: &str,
    attachments: &Value,
    transferred: Option<&[(Value, Vec<u8>)]>,
    limit: u64,
) -> ControlResult {
    let items = manifest(attachments)?;
    if transferred.is_some_and(|v| v.len() != items.len()) {
        return Err(denied());
    }
    let mut hashes = vec![];
    let mut remaining = if limit == 0 { u64::MAX } else { limit };
    for (idx, item) in items.iter().enumerate() {
        let size = item["size"].as_u64().ok_or_else(invalid)?;
        remaining = remaining.checked_sub(size).ok_or_else(invalid)?;
        let saved;
        let data = if let Some(parts) = transferred {
            if &parts[idx].0 != item {
                return Err(denied());
            }
            &parts[idx].1
        } else {
            saved = store
                .read(
                    room,
                    text(&item["attachment_id"])?,
                    member,
                    Some(text(&item["event_id"])?),
                )
                .map_err(fault)?;
            check_item(item, &Value::Object(saved.attachment))?;
            &saved.data
        };
        if data.len() as u64 != size {
            return Err(denied());
        }
        validate_mime_and_kind(data, text(&item["kind"])?, text(&item["mime"])?).map_err(fault)?;
        let digest = format!("{:x}", Sha256::digest(data));
        let r = reference(root, item, &digest)?;
        private_dir(&root.join(&digest))?;
        publish(Path::new(text(&r["path"])?), data)?;
        hashes.push(digest);
    }
    attested_submission_payload(root, prompt, attachments, &json!(hashes), true)
}

pub fn matches_permanent_file_refusals(value: &str) -> bool {
    matches!(value, "invalid_params" | "permission_denied")
}
