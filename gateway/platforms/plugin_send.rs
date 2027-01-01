//! Explicit, sequential standalone delivery. The host supplies transport and media authorization.
use super::_shared::{send_error, DeliveryOutcome};
use crate::gateway::platform_adapter::{Media, MediaKind, Outbound, Payload, Receipt};
use serde_json::{json, Value};
#[derive(Default)]
pub struct SenderFacts {
    pub origin: Option<String>,
    pub origin_session_id: Option<String>,
    pub delegated: bool,
}
pub fn sender_facts(read: impl Fn(&str) -> Option<String>, delegated: bool) -> SenderFacts {
    SenderFacts {
        origin: read("AMATERAS_SESSION_PLATFORM").filter(|x| !x.is_empty()),
        origin_session_id: read("AMATERAS_SESSION_ID").filter(|x| !x.is_empty()),
        delegated,
    }
}
fn extension(path: &str) -> String {
    std::path::Path::new(path)
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub fn is_ogg_opus(path: &str, page: &[u8]) -> bool {
    matches!(extension(path).as_str(), "ogg" | "opus" | "oga")
        && page.starts_with(b"OggS")
        && page
            .get(26)
            .and_then(|n| page.get(27 + usize::from(*n)..))
            .is_some_and(|v| v.starts_with(b"OpusHead"))
}
pub fn media(path: &str, voice: bool, force_document: bool) -> Media {
    let ext = extension(path);
    let kind = if force_document {
        MediaKind::Document
    } else if voice {
        MediaKind::Voice
    } else {
        match ext.as_str() {
            "mp3" | "wav" | "flac" | "ogg" | "oga" | "opus" | "aac" | "m4a" => MediaKind::Voice,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" => MediaKind::Image,
            "mp4" | "webm" | "mov" | "avi" | "mkv" => MediaKind::Video,
            _ => MediaKind::Document,
        }
    };
    Media {
        kind,
        source: path.into(),
        filename: None,
        is_voice: !force_document && (voice || matches!(ext.as_str(), "ogg" | "oga" | "opus")),
    }
}
#[derive(Default)]
pub struct StandaloneSender {
    pub sender: SenderFacts,
    pub thread_id: Option<String>,
    pub caption: Option<String>,
    pub force_document: bool,
    pub notify: Option<bool>,
    pub job_id: Option<String>,
    pub opus_voice: bool,
}
impl StandaloneSender {
    pub fn plan(
        &self,
        chat: &str,
        message: &str,
        files: &[(String, bool)],
    ) -> Result<Vec<Outbound>, String> {
        if chat.trim().is_empty() {
            return Err("Missing chat".into());
        }
        let mut meta = json!({});
        if let Some(notify) = self.notify {
            meta["notify"] = notify.into();
        }
        if let Some(job) = &self.job_id {
            meta["job_id"] = job.clone().into();
        }
        let make = |text: &str, payload| Outbound {
            chat_id: chat.into(),
            text: text.into(),
            thread_id: self.thread_id.clone(),
            payload,
            metadata: (meta != json!({})).then(|| meta.clone()),
            origin: self.sender.origin.clone(),
            origin_session_id: self.sender.origin_session_id.clone(),
            delegated: self.sender.delegated,
            ..Default::default()
        };
        let mut batch = Vec::new();
        if !message.trim().is_empty() {
            batch.push(make(message, None));
        }
        for (i, (path, voice)) in files.iter().enumerate() {
            if path.trim().is_empty() || path.contains('\0') {
                return Err("Invalid media source".into());
            }
            let caption = if i == 0 {
                self.caption.as_deref().unwrap_or("")
            } else {
                ""
            };
            batch.push(make(
                caption,
                Some(Payload::Media(media(path, *voice, self.force_document))),
            ));
        }
        if batch.is_empty() {
            return Err("Nothing to send".into());
        }
        Ok(batch)
    }
    /// Host must authorize each item and pin media before sending. Opus conversion is host-local.
    pub fn deliver(
        &self,
        chat: &str,
        message: &str,
        files: &[(String, bool)],
        mut host: impl FnMut(Outbound, bool) -> Receipt,
    ) -> Value {
        let batch = match self.plan(chat, message, files) {
            Ok(v) => v,
            Err(e) => return send_error(&e, false),
        };
        let mut outcome = DeliveryOutcome::default();
        let mut newest = None;
        for item in batch {
            let opus =
                self.opus_voice && matches!(&item.payload,Some(Payload::Media(m)) if m.is_voice);
            let r = host(item, opus);
            let mut ids = r.delivered_ids.iter().filter(|x| !x.is_empty()).peekable();
            if ids.peek().is_none() && (r.success || !r.is_final) {
                outcome.landed(r.message_id.as_deref());
            }
            for id in ids {
                outcome.landed(Some(id));
                newest = Some(id.clone());
            }
            if r.uncertain {
                outcome.ambiguous();
            }
            if !r.success && r.is_final {
                let mut error = send_error(
                    r.error
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("The message was not sent"),
                    false,
                );
                if r.permanent {
                    error["permanent"] = true.into();
                }
                if r.delivered_text.as_deref().is_some_and(|t| !t.is_empty()) {
                    outcome.landed(None);
                }
                return outcome.failure(error, r.never_sent);
            }
            newest = r.message_id.filter(|id| !id.is_empty()).or(newest);
        }
        let mut result = outcome.split_fields();
        result["success"] = true.into();
        result["message_id"] = json!(newest);
        if !files.is_empty() {
            result["media_delivered"] = true.into();
        }
        result
    }
}

crate::native::inputs::edits! {
    Failure {
        pop_retryable remove ["retryable"] => null,
    }
}

crate::native::inputs::assign! {
    Failure {
        set_permanent ["permanent"] => true,
    }
}
