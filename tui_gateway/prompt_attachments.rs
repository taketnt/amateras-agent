//! Stage approved host files and browser receipts for an individual session.
use crate::hermes_cli::{
    staged_uploads::{live_home, open_receipt, publish_attachment},
    web_routers::chat_image_decode::decode_base64,
    web_upload_limit::WEBAPP_ATTACHMENT_MAX_BYTES,
};
use serde_json::Value;
use std::{
    fs::File,
    io::ErrorKind,
    path::{Path, PathBuf},
};
pub const ATTACHMENT_MAX_BYTES: usize = 256 * 1024 * 1024;
pub fn sanitize_name(raw: &str) -> String {
    let mut name = String::new();
    let mut replaced = false;
    for ch in raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
    {
        if ch.is_control() {
            if !replaced {
                name.push('_')
            }
            replaced = true
        } else {
            name.push(ch);
            replaced = false
        }
    }
    let name = name.trim().trim_matches('.');
    if name.is_empty() {
        "attachment".into()
    } else {
        name.into()
    }
}
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
pub fn format_ref_value(raw: &str) -> String {
    let line = raw.rsplit_once(':').is_some_and(|(_, v)| {
        digits(v)
            || v.split_once('-')
                .is_some_and(|(a, b)| digits(a) && digits(b))
    });
    if !line
        && !raw.ends_with([',', '.', ';', '!', '?'])
        && !raw
            .chars()
            .any(|c| c.is_whitespace() || "()[]{}<>\"'`".contains(c))
    {
        return raw.into();
    }
    for quote in ['`', '"', '\''] {
        if !raw.contains(quote) {
            return format!("{quote}{raw}{quote}");
        }
    }
    raw.into()
}
pub fn decode_inline(raw: &str, limit: Option<usize>) -> Result<Vec<u8>, u16> {
    let cap = limit
        .unwrap_or(ATTACHMENT_MAX_BYTES)
        .min(ATTACHMENT_MAX_BYTES);
    let mut encoded = raw.trim();
    if encoded
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        let (header, body) = encoded[5..].split_once(',').ok_or(400u16)?;
        let mut parts = header.split(';');
        let _mime = parts.next();
        if !parts
            .next_back()
            .is_some_and(|p| p.eq_ignore_ascii_case("base64"))
            || parts.any(|p| {
                !p.split_once('=')
                    .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            })
        {
            return Err(400);
        }
        encoded = body;
    }
    if !encoded.chars().any(char::is_whitespace) {
        return decode_base64(encoded, cap);
    }
    let mut cleaned = String::new();
    for c in encoded.chars().filter(|c| !c.is_whitespace()) {
        if cleaned.len() >= cap.div_ceil(3) * 4 {
            return Err(413);
        }
        cleaned.push(c)
    }
    decode_base64(&cleaned, cap)
}
#[derive(Debug)]
pub struct Attachment {
    pub path: PathBuf,
    pub uploaded: bool,
    pub reference: String,
}
pub struct SessionFiles {
    home: PathBuf,
    workspace: PathBuf,
}
impl SessionFiles {
    pub fn new(home: &Path, workspace: &Path) -> Result<Self, u16> {
        let home = live_home(home)?;
        let workspace = workspace.canonicalize().map_err(|_| 404u16)?;
        if !workspace.is_dir() {
            return Err(400);
        }
        Ok(Self { home, workspace })
    }
    fn result(&self, path: PathBuf, uploaded: bool) -> Result<Attachment, u16> {
        let raw = path
            .strip_prefix(&self.workspace)
            .unwrap_or(&path)
            .to_str()
            .ok_or(400u16)?;
        let reference = format_ref_value(&raw.replace(std::path::MAIN_SEPARATOR, "/"));
        Ok(Attachment {
            path,
            uploaded,
            reference,
        })
    }
    pub fn browser(
        &self,
        descriptor: &Value,
        installation: &str,
        allowed: &[PathBuf],
    ) -> Result<Attachment, u16> {
        let (path, source) = open_receipt(descriptor, installation, allowed)?;
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(400u16)?;
        self.result(
            publish_attachment(
                &self.home,
                &sanitize_name(name),
                source,
                WEBAPP_ATTACHMENT_MAX_BYTES as u64,
            )?,
            true,
        )
    }
    pub fn inline(&self, name: &str, url: &str, limit: Option<usize>) -> Result<Attachment, u16> {
        let bytes = decode_inline(url, limit)?;
        self.result(
            publish_attachment(
                &self.home,
                &sanitize_name(name),
                bytes.as_slice(),
                bytes.len() as u64,
            )?,
            true,
        )
    }
    /// Only the local picker may supply a path outside the workspace.
    /// Never pass an untrusted request path directly to this method.
    pub fn selected(&self, path: &Path, limit: Option<u64>) -> Result<Attachment, u16> {
        live_home(&self.home)?;
        let error = |e: std::io::Error| match e.kind() {
            ErrorKind::NotFound => 404u16,
            ErrorKind::PermissionDenied => 403,
            _ => 500,
        };
        let path = path.canonicalize().map_err(error)?;
        if !path.is_file() {
            return Err(400);
        }
        let file = File::open(&path).map_err(error)?;
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(400u16)?;
        let staged =
            path.parent() == Some(self.home.join("uploads").as_path()) && name.starts_with("web-");
        if !staged && path.starts_with(&self.workspace) {
            return self.result(path, false);
        }
        let cap = limit.unwrap_or(u64::MAX);
        self.result(
            publish_attachment(&self.home, &sanitize_name(name), file, cap)?,
            true,
        )
    }
}

use super::{
    method_ctx::{Handler, Outgoing},
    server_requests::Answer,
};
use crate::gateway::{
    session_ancillary,
    session_contract::AuthorityRefusal,
    session_controls::{denied, invalid, AuthorityConnection, ControlResult},
};
use serde_json::json;
use std::collections::BTreeMap;

fn refusal(status: u16) -> AuthorityRefusal {
    match status {
        403 => denied(),
        400 | 404 | 413 => invalid(),
        _ => AuthorityRefusal::new("storage_unavailable"),
    }
}
/// A host binds this handler to the profile and session at launch.
/// Picker paths and sibling homes must come from the host, never from RPC fields.
pub struct AttachmentScope<'a> {
    pub session: &'a str,
    pub profile: &'a str,
    pub files: &'a SessionFiles,
    pub installation: &'a str,
    pub siblings: &'a [PathBuf],
    pub picked: BTreeMap<String, PathBuf>,
    pub moving_workspace: bool,
}
impl AttachmentScope<'_> {
    pub fn attach(&self, actor: &AuthorityConnection, params: &Value) -> ControlResult {
        if actor.profile() != self.profile || params["session_id"].as_str() != Some(self.session) {
            return Err(denied());
        }
        let mut homes = vec![self.files.home.clone()];
        if actor.host_scoped() {
            homes.extend_from_slice(self.siblings)
        }
        session_ancillary::attach_file(
            actor,
            params,
            |home| homes.iter().any(|p| p == Path::new(home)),
            |_, p| {
                let text = |key: &str| p[key].as_str().unwrap_or_default().trim();
                let raw = text("path");
                let data = text("data_url");
                let name = text("name");
                let staged = &p["staged_upload"];
                // A receipt is authoritative. Falling back would turn a revoked
                // receipt into an unrelated local read.
                let attachment = if !staged.is_null() {
                    self.files.browser(staged, self.installation, &homes)
                } else {
                    let inline = || {
                        let filename = if name.is_empty() { raw } else { name };
                        self.files.inline(filename, data, None)
                    };
                    if let Some(path) = self.picked.get(raw).filter(|_| !raw.is_empty()) {
                        if path.canonicalize().is_ok_and(|p| p != *path) {
                            return Err(denied());
                        }
                        match self.files.selected(path, None) {
                            Err(403 | 404) if !data.is_empty() => inline(),
                            other => other,
                        }
                    } else if !data.is_empty() {
                        inline()
                    } else if raw.is_empty() {
                        return Err(invalid());
                    } else {
                        return Err(denied());
                    }
                }
                .map_err(refusal)?;
                let file = &attachment.path;
                let display = if self.moving_workspace {
                    file.as_path()
                } else {
                    file.strip_prefix(&self.files.workspace).unwrap_or(file)
                };
                let reference = display
                    .to_str()
                    .ok_or_else(invalid)?
                    .replace(std::path::MAIN_SEPARATOR, "/");
                let filename = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(invalid)?;
                Ok(
                    json!({"attached":true,"name":filename,"path":file,"uploaded":attachment.uploaded,"ref_path":reference,"ref_text":format!("@file:{}",format_ref_value(&reference))}),
                )
            },
        )
    }
}

/// Mount the file handler without taking over other methods, replies or events.
pub struct WithAttachments<'a, H> {
    pub host: &'a mut H,
    pub scope: AttachmentScope<'a>,
}
impl<H: Handler> Handler for WithAttachments<'_, H> {
    fn owns(&self, actor: &AuthorityConnection, sid: &str) -> bool {
        self.host.owns(actor, sid)
    }
    fn accepts(&self, actor: &AuthorityConnection, method: &str) -> bool {
        if method == "file.attach" {
            actor.profile() == self.scope.profile && actor.allows("session:submit")
        } else {
            self.host.accepts(actor, method)
        }
    }
    fn call(&mut self, actor: &AuthorityConnection, method: &str, p: &Value) -> ControlResult {
        if method != "file.attach" {
            return self.host.call(actor, method, p);
        }
        self.host.owner(actor, self.scope.session)?;
        self.scope.attach(actor, p)
    }
    fn activity(&mut self, actor: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(actor, p)
    }
    fn answer(&mut self, actor: &AuthorityConnection, a: Answer) {
        self.host.answer(actor, a)
    }
    fn profile_preference(
        &mut self,
        actor: &AuthorityConnection,
        method: &str,
        p: &Value,
    ) -> ControlResult {
        self.host.profile_preference(actor, method, p)
    }
    fn next_outgoing(&mut self, actor: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(actor)
    }
}
