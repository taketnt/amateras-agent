//! Attachment admission and authority-bound access to an injected room repository.
pub use crate::persistence::gateway::hosted_rooms::AttachmentData;
use crate::persistence::gateway::hosted_rooms::{
    AttachmentCommit, CommitMessageWithReceiptRequest, HostedPlacement,
    HostedRoomAttachmentRepository, HostedRoomError, Object, PutRequest, ReadRangeRequest,
    ReadRequest, ReadViewerRequest, RoomErrorKind, RoomResult,
};
pub use crate::session_rules::hosted_attachments::*;
use crate::session_rules::hosted_rooms::identifier;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
pub fn default_attachment_root(db: &Path) -> PathBuf {
    db.parent()
        .unwrap_or_else(|| Path::new(""))
        .join("hosted-room-attachments")
}
fn invalid(message: impl Into<String>) -> HostedRoomError {
    HostedRoomError::Room {
        kind: RoomErrorKind::AttachmentError,
        message: message.into(),
    }
}
fn id(raw: &str) -> RoomResult<String> {
    identifier(&json!(raw), "identifier", MAX_IDENTIFIER_CHARS).map_err(invalid)
}
fn attachment_id(raw: &str) -> RoomResult<&str> {
    let raw = raw.trim();
    if raw.strip_prefix("att_").is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    }) {
        Ok(raw)
    } else {
        Err(invalid("invalid attachment_id"))
    }
}
pub fn sniff_known_mime(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "image/gif"
    } else if data.starts_with(b"BM") {
        "image/bmp"
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(&b"WEBP"[..]) {
        "image/webp"
    } else if data.starts_with(b"%PDF-") {
        "application/pdf"
    } else if data.starts_with(b"PK\x03\x04") {
        "application/zip"
    } else if data.starts_with(b"\x1f\x8b") {
        "application/gzip"
    } else if !data.contains(&0) && std::str::from_utf8(data).is_ok() {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}
pub fn validate_mime_and_kind(data: &[u8], kind: &str, mime: &str) -> RoomResult<()> {
    let observed = sniff_known_mime(data);
    let ok = match kind {
        "image" => mime.starts_with("image/") && observed == mime,
        "pdf" => mime == "application/pdf" && observed == mime,
        "file" => {
            !mime.starts_with("image/")
                && mime != "application/pdf"
                && (!mime.starts_with("text/") || observed == "text/plain")
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(invalid("attachment bytes or kind do not match MIME type"))
    }
}
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn encode_content_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let word = u32::from_be_bytes([
            0,
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ]);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                ALPHABET[((word >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
pub fn decode_content_base64(raw: &str) -> RoomResult<Vec<u8>> {
    if raw.is_empty()
        || raw.len() % 4 != 0
        || raw.len() > MAX_ATTACHMENT_BYTES.div_ceil(3) as usize * 4
    {
        return Err(invalid("invalid attachment encoding or size"));
    }
    let core = raw.trim_end_matches('=');
    if raw.len() - core.len() > 2 {
        return Err(invalid("invalid base64 padding"));
    }
    let mut out = Vec::with_capacity(raw.len() / 4 * 3);
    let mut bits = 0;
    let mut value = 0u16;
    for b in core.bytes() {
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(invalid("invalid base64")),
        };
        value = (value << 6) | u16::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8);
        }
    }
    if out.is_empty() || out.len() as u64 > MAX_ATTACHMENT_BYTES {
        return Err(invalid("invalid attachment size"));
    }
    Ok(out)
}
pub struct HostedRoomAttachmentStore<'a> {
    pub repository: &'a dyn HostedRoomAttachmentRepository,
    pub placement: HostedPlacement,
    pub clock: Option<&'a dyn Fn() -> f64>,
}
impl HostedRoomAttachmentStore<'_> {
    fn now(&self) -> Option<f64> {
        self.clock.map(|c| c())
    }
    pub fn prepare(&self) -> RoomResult<()> {
        self.repository.prepare(self.placement, self.now())
    }
    pub fn put(
        &self,
        room: &str,
        upload: &str,
        kind: &str,
        name: &str,
        mime: &str,
        data: &[u8],
    ) -> RoomResult<Object> {
        if data.is_empty() || data.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(invalid("invalid attachment size"));
        }
        let mime = mime.trim().to_ascii_lowercase();
        let name = name.trim();
        if matches!(name, "" | "." | "..")
            || name.contains(['/', '\\', '\0', '\r', '\n'])
            || name.chars().count() > MAX_ATTACHMENT_NAME_CHARS
        {
            return Err(invalid("invalid attachment name"));
        }
        let valid = |s: &str| {
            s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
        };
        if mime.len() > MAX_ATTACHMENT_MIME_CHARS
            || !mime
                .split_once('/')
                .is_some_and(|(a, b)| valid(a) && valid(b))
        {
            return Err(invalid("invalid MIME type"));
        }
        validate_mime_and_kind(data, kind, &mime)?;
        self.repository.put(PutRequest {
            placement: self.placement,
            room_id: &id(room)?,
            upload_id: &id(upload)?,
            kind,
            name,
            mime: &mime,
            data,
            now: self.now(),
        })
    }
    #[allow(clippy::too_many_arguments)] // Keep the upstream call signature.
    pub fn commit_message_with_receipt(
        &self,
        room: &str,
        event: &str,
        manifest: &Value,
        recipients: &[String],
        viewer_access: bool,
        retention_seconds: Option<f64>,
        hold_until_event: bool,
    ) -> RoomResult<AttachmentCommit> {
        let values = validate_manifest(manifest).map_err(invalid)?;
        let objects: Vec<Object> = values
            .into_iter()
            .filter_map(|v| {
                if let Value::Object(o) = v {
                    Some(o)
                } else {
                    None
                }
            })
            .collect();
        let ids = recipients
            .iter()
            .map(|s| id(s))
            .collect::<RoomResult<Vec<_>>>()?;
        if ids.is_empty() || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(invalid("expected nonempty unique recipients"));
        }
        self.repository
            .commit_message_with_receipt(CommitMessageWithReceiptRequest {
                placement: self.placement,
                room_id: &id(room)?,
                event_id: &id(event)?,
                manifest: &objects,
                recipient_member_ids: &ids,
                viewer_access,
                retention_seconds,
                hold_until_event,
                now: self.now(),
            })
    }
    #[allow(clippy::too_many_arguments)] // Keep the upstream call signature.
    pub fn commit_message(
        &self,
        room: &str,
        event: &str,
        manifest: &Value,
        recipients: &[String],
        viewer_access: bool,
        retention: Option<f64>,
        hold: bool,
    ) -> RoomResult<Vec<Object>> {
        Ok(self
            .commit_message_with_receipt(
                room,
                event,
                manifest,
                recipients,
                viewer_access,
                retention,
                hold,
            )?
            .0)
    }
    pub fn abort_message_commit(
        &self,
        room: &str,
        event: &str,
        attachments: &[String],
    ) -> RoomResult<i64> {
        let ids = attachments
            .iter()
            .map(|s| attachment_id(s).map(str::to_string))
            .collect::<RoomResult<Vec<_>>>()?;
        self.repository.abort_message_commit(
            self.placement,
            &id(room)?,
            &id(event)?,
            &ids,
            self.now(),
        )
    }
    pub fn read(
        &self,
        room: &str,
        attachment: &str,
        recipient: &str,
        event: Option<&str>,
    ) -> RoomResult<AttachmentData> {
        self.repository.read(ReadRequest {
            placement: self.placement,
            room_id: &id(room)?,
            attachment_id: attachment_id(attachment)?,
            recipient_member_id: Some(&id(recipient)?),
            event_id: event.map(id).transpose()?.as_deref(),
            viewer: false,
            now: self.now(),
        })
    }
    pub fn describe(
        &self,
        room: &str,
        attachment: &str,
        recipient: &str,
        event: &str,
    ) -> RoomResult<Object> {
        self.repository.describe(
            self.placement,
            &id(room)?,
            attachment_id(attachment)?,
            &id(recipient)?,
            &id(event)?,
            self.now(),
        )
    }
    pub fn read_range(
        &self,
        room: &str,
        attachment: &str,
        recipient: &str,
        event: &str,
        offset: i64,
        length: i64,
    ) -> RoomResult<AttachmentData> {
        if offset < 0 || length <= 0 || offset.checked_add(length).is_none() {
            return Err(invalid("invalid attachment range"));
        }
        self.repository.read_range(ReadRangeRequest {
            placement: self.placement,
            room_id: &id(room)?,
            attachment_id: attachment_id(attachment)?,
            recipient_member_id: &id(recipient)?,
            event_id: &id(event)?,
            offset,
            length,
            now: self.now(),
        })
    }
    pub fn read_viewer(
        &self,
        room: &str,
        attachment: &str,
        recipient: Option<&str>,
        event: Option<&str>,
        gateway: &str,
        epoch: i64,
    ) -> RoomResult<AttachmentData> {
        if epoch < 1 {
            return Err(invalid("invalid authority_epoch"));
        }
        self.repository.read_viewer(ReadViewerRequest {
            placement: self.placement,
            room_id: &id(room)?,
            attachment_id: attachment_id(attachment)?,
            recipient_member_id: recipient.map(id).transpose()?.as_deref(),
            event_id: event.map(id).transpose()?.as_deref(),
            authority_gateway_id: &id(gateway)?,
            authority_epoch: epoch,
            now: self.now(),
        })
    }
}
