use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/chat/file-upload", "upload_chat_file")
        .router("uploads")
        .surface("browser_files")
        .body("UploadFile", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::assign! {
    Result {
        set_staged_upload ["staged_upload"],
    }
}

use super::{
    _common::settings_owner,
    chat_image_decode::{check_image, decode_data_url, sanitize_filename, ImageCodec},
    files::lookup_chat_media_mimes,
};
use crate::agent::media_input::{
    matches_ambiguous_extensions, matches_audio_extensions, matches_video_extensions,
};
use crate::hermes_cli::{
    staged_uploads::{
        live_home, publish_chat_media, publish_staged_upload, staged_upload_descriptor,
    },
    web_deps::{Host, Invocation},
    web_server_sessions::Response as Reply,
    web_upload_limit::{
        browser_file, CHAT_IMAGE_MAX_BYTES, CHAT_MEDIA_MAX_BYTES, WEBAPP_ATTACHMENT_MAX_BYTES,
    },
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Audio,
    Video,
}
pub trait Streams {
    fn probe(&self, path: &Path) -> Option<StreamKind>;
}
impl Streams for () {
    fn probe(&self, _: &Path) -> Option<StreamKind> {
        None
    }
}
pub fn clip_type(ext: &str, detected: Option<StreamKind>) -> Result<String, u16> {
    let fallback = if matches_audio_extensions(ext) {
        StreamKind::Audio
    } else if matches_video_extensions(ext) {
        StreamKind::Video
    } else {
        return Err(400);
    };
    let kind = if matches_ambiguous_extensions(ext) {
        detected.unwrap_or(fallback)
    } else {
        fallback
    };
    let category = match kind {
        StreamKind::Audio => "audio",
        StreamKind::Video => "video",
    };
    let subtype = lookup_chat_media_mimes(ext)
        .and_then(|m| m.split_once('/'))
        .map(|(_, s)| s)
        .unwrap_or(&ext[1..]);
    Ok(format!("{category}/{subtype}"))
}

pub struct Uploads<'a> {
    pub profiles: BTreeMap<String, PathBuf>,
    pub default_profile: &'a str,
    pub install_id: Option<&'a str>,
    pub writable: bool,
    pub images: &'a dyn ImageCodec,
    pub streams: &'a dyn Streams,
}
impl Uploads<'_> {
    fn store_media(
        &self,
        home: &Path,
        filename: &str,
        raw: &[u8],
        declared: &str,
        clip: bool,
    ) -> Reply {
        let name = sanitize_filename(filename);
        let path = Path::new(&name);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let (target, mime, size) = if clip {
            if raw.len() > CHAT_MEDIA_MAX_BYTES {
                return Err(413);
            }
            let suffix = path.extension().and_then(|s| s.to_str()).ok_or(400u16)?;
            let ext = format!(".{}", suffix.to_ascii_lowercase());
            let fallback = clip_type(&ext, None)?;
            let target = publish_chat_media(home, stem, &ext, true, raw)?;
            let mime = if matches_ambiguous_extensions(&ext) {
                clip_type(&ext, self.streams.probe(&target))?
            } else {
                fallback
            };
            (target, mime, raw.len())
        } else {
            let image = check_image(raw, declared, self.images)?;
            let target = publish_chat_media(home, stem, image.ext, false, &image.bytes)?;
            (target, image.mime.into(), image.bytes.len())
        };
        let name = target.file_name().and_then(|s| s.to_str()).ok_or(500u16)?;
        Ok(json!({"ok":true,"path":target,"name":name,"bytes":size,"mime_type":mime}))
    }
}
impl Host for Uploads<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        let route = call.request.route;
        self.writable
            && route.method == "POST"
            && matches!(
                route.operation,
                "upload_chat_file" | "upload_chat_image" | "upload_chat_media"
            )
            && settings_owner(call, self.default_profile).is_ok()
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        if call.json.is_some_and(|v| {
            v.get("profile")
                .is_some_and(|p| p.as_str() != args["profile"].as_str())
        }) {
            return Err(400);
        }
        let owner = settings_owner(&call, self.default_profile)?;
        let home = live_home(self.profiles.get(owner).ok_or(404u16)?)?;
        if home.to_str().is_none() {
            return Err(500);
        }
        let mime = call.content_type.unwrap_or_default();
        if call.request.route.operation == "upload_chat_file" {
            let file = browser_file(mime, call.raw, WEBAPP_ATTACHMENT_MAX_BYTES)?;
            let (path, size) = publish_staged_upload(&home, &file.filename, file.bytes)?;
            let mut response = json!({"ok":true,"path":path,"size":size});
            if let Some(receipt) = staged_upload_descriptor(&path, &home, self.install_id) {
                response["staged_upload"] = receipt
            }
            return Ok(response);
        }
        let clip = call.request.route.operation == "upload_chat_media";
        let cap = if clip {
            CHAT_MEDIA_MAX_BYTES
        } else {
            CHAT_IMAGE_MAX_BYTES
        };
        if let Some(body) = call.json {
            let (data, declared) = decode_data_url(body["data_url"].as_str().ok_or(422u16)?, cap)?;
            self.store_media(
                &home,
                body["filename"].as_str().unwrap_or(""),
                &data,
                declared,
                clip,
            )
        } else {
            let file = browser_file(mime, call.raw, cap)?;
            self.store_media(&home, &file.filename, file.bytes, file.mime, clip)
        }
    }
}
