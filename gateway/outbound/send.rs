//! Explicit send operation. The caller supplies an authorized transport and pinned media.
use super::{
    senders::*,
    targets::{Resolver, Target},
};
use crate::gateway::{
    mirror::MirrorTarget,
    platform_adapter::{Outbound, Payload, PlatformSettings, Receipt},
    platforms::{
        base::{truncate_message, MediaScope},
        docker_media_paths::{stage_docker_media, PinnedSource},
        plugin_send::{sender_facts, StandaloneSender},
        send_targets::StandaloneSendPolicy,
    },
    session_context::SessionContext,
};
use serde_json::{json, Value};
use std::{path::Path, time::SystemTime};

pub struct SendContext<'a> {
    pub resolver: Resolver<'a>,
    pub platform: &'a str,
    pub settings: &'a PlatformSettings,
    pub session: &'a SessionContext,
    pub slack_members: &'a [Value],
    pub slack_dms: &'a Value,
    pub policy: StandaloneSendPolicy,
    pub media: &'a MediaScope,
    pub source: &'a dyn PinnedSource,
    pub max_bytes: usize,
    pub total_bytes: usize,
    pub text_limit: usize,
    pub delegated: bool,
}

pub trait Sender {
    fn interrupted(&self) -> bool;
    fn authorized(&self, profile: &str, target: &Target) -> bool;
    fn extract_media(&self, text: &str) -> Result<(String, Vec<Attachment>), String>;
    fn redact(&self, detail: &str) -> String;
    /// For media, consume only the provided bytes. Never reopen a path.
    fn send(&mut self, target: &Target, request: Outbound, bytes: Option<&[u8]>) -> Receipt;
    fn mirror(&mut self, _target: &MirrorTarget<'_>, _text: &str) -> bool {
        false
    }
}

pub fn maybe_skip_cron_duplicate_send(session: &SessionContext, target: &Target) -> Option<Value> {
    let empty = Value::Null;
    let read = |key: &str| session.get_session_env(key, &empty, "").trim();
    let thread = read("AMATERAS_CRON_AUTO_DELIVER_THREAD_ID");
    (read("AMATERAS_CRON_AUTO_DELIVER_PLATFORM").eq_ignore_ascii_case(&target.platform)
        && read("AMATERAS_CRON_AUTO_DELIVER_CHAT_ID") == target.chat_id
        && target.thread_id.as_deref().unwrap_or("") == thread)
        .then(|| {
            json!({"success":true, "skipped":true,
            "reason":"cron_auto_delivery_duplicate_target","target":target.label()})
        })
}

pub fn send_message_tool(args: &Value, ctx: &SendContext<'_>, host: &mut dyn Sender) -> Value {
    match handle_send(args, ctx, host) {
        Ok(result) => result,
        Err(err) => json!({"error":sanitize_error_text(&err, &|s| host.redact(s))}),
    }
}

fn handle_send(
    args: &Value,
    ctx: &SendContext<'_>,
    host: &mut dyn Sender,
) -> Result<Value, String> {
    if args.get("action").is_some_and(|a| a != "send") {
        return Err("Only send is supported".into());
    }
    let raw = args["target"].as_str().ok_or("Missing target")?;
    let message = args["message"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("Missing message")?;
    if host.interrupted() {
        return Err("Interrupted".into());
    }
    let (mut target, home) = ctx
        .resolver
        .resolve_tool_target(raw, ctx.settings.home_channel.as_ref())?;
    let profile = ctx.resolver.profile;
    if ctx.platform != target.platform
        || !ctx.settings.enabled
        || !host.authorized(profile, &target)
    {
        return Err("Delivery not authorized".into());
    }
    if let Some(skip) = maybe_skip_cron_duplicate_send(ctx.session, &target) {
        return Ok(skip);
    }
    if target.platform == "slack" {
        let id = resolve_slack_user_target(&target.chat_id, ctx.slack_members, ctx.slack_dms)?;
        target = ctx
            .resolver
            .validated_target("slack", (id, target.thread_id.clone()))?;
        if !host.authorized(profile, &target) {
            return Err("Slack destination refused".into());
        }
        if let Some(skip) = maybe_skip_cron_duplicate_send(ctx.session, &target) {
            return Ok(skip);
        }
    }
    let (text, requested) = host
        .extract_media(&message.replace("[[as_document]]", ""))
        .map_err(|_| "Failed to extract media")?;
    let now = SystemTime::now();
    let valid: Vec<_> = requested
        .iter()
        .filter_map(|(file, voice)| {
            if !ctx.policy.media && !ctx.policy.media_via_adapter {
                return None;
            }
            let path = ctx.media.validate(Path::new(file), now)?;
            path.to_str()?;
            Some((path, *voice))
        })
        .collect();
    let paths: Vec<_> = valid.iter().map(|(p, _)| p.clone()).collect();
    let staged = stage_docker_media(ctx.source, &paths, ctx.max_bytes, ctx.total_bytes);
    let files: Vec<_> = valid
        .iter()
        .filter(|(p, _)| staged.pinned.contains_key(p))
        .map(|(p, v)| (p.to_string_lossy().into_owned(), *v))
        .collect();
    let dropped = requested.len() - files.len();
    let limit = if ctx.text_limit == 0 {
        DEFAULT_CAPTION_LIMIT
    } else {
        DEFAULT_CAPTION_LIMIT.min(ctx.text_limit)
    };
    let (caption, body) = if ctx.policy.captionable {
        media_caption_split(&text, &files, limit)
    } else {
        (None, text.as_str())
    };
    let empty = Value::Null;
    let sender = StandaloneSender {
        sender: sender_facts(
            |k| {
                let v = ctx.session.get_session_env(k, &empty, "");
                (!v.is_empty()).then(|| v.to_owned())
            },
            ctx.delegated,
        ),
        thread_id: target.thread_id.clone(),
        force_document: message.contains("[[as_document]]"),
        caption: caption.map(str::to_owned),
        ..Default::default()
    };
    let mut batch = Vec::new();
    if !body.trim().is_empty() {
        let chunks = if ctx.text_limit == 0 {
            vec![body.to_owned()]
        } else {
            truncate_message(body, ctx.text_limit, None)
        };
        if chunks.is_empty() {
            return Err("Message cannot fit platform limit".into());
        }
        for chunk in chunks {
            batch.extend(sender.plan(&target.chat_id, &chunk, &[])?);
        }
    }
    if !files.is_empty() {
        batch.extend(sender.plan(&target.chat_id, "", &files)?);
    }
    if batch.is_empty() {
        return Err("Nothing deliverable".into());
    }
    if ctx.policy.mentions {
        let mentions = match args.get("mentions") {
            Some(Value::String(name)) => json!([name]),
            Some(Value::Array(names)) if names.iter().all(Value::is_string) => json!(names),
            None | Some(Value::Null) => Value::Null,
            _ => return Err("Invalid mentions".into()),
        };
        if !mentions.is_null() {
            batch[0].metadata = Some(json!({"mentions":mentions}));
        }
    }
    let mut ids = Vec::new();
    for (i, mut request) in batch.into_iter().enumerate() {
        if host.interrupted() || !host.authorized(profile, &target) {
            return Ok(
                json!({"success":false,"partial_success":i>0,"delivered_ids":ids,
                "error":"Delivery interrupted or permission revoked"}),
            );
        }
        let bytes = if let Some(Payload::Media(m)) = &mut request.payload {
            let path = Path::new(&m.source);
            let data = staged.pinned.get(path).ok_or("Unpinned media")?;
            m.filename = path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
            m.source = m.filename.clone().unwrap_or_default();
            Some(data.as_ref())
        } else {
            None
        };
        let receipt = host.send(&target, request, bytes);
        let partial = i > 0 || !receipt.delivered_ids.is_empty();
        ids.extend(receipt.delivered_ids);
        if let Some(id) = receipt.message_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if !receipt.success || receipt.uncertain {
            let error = sanitize_error_text(
                receipt.error.as_deref().unwrap_or("Delivery failed"),
                &|s| host.redact(s),
            );
            return Ok(
                json!({"success":false,"partial_success":partial,"delivered_ids":ids,
                "uncertain":receipt.uncertain,"error":error}),
            );
        }
    }
    let mut result = json!({"success":dropped==0,"platform":target.platform,"chat_id":target.chat_id,"delivered_ids":ids});
    if home {
        result["note"] = format!("Sent to {} home channel", target.platform).into();
    }
    if dropped > 0 {
        result["partial_success"] = true.into();
        result["media_dropped"] = json!(dropped);
        result["error"] = format!("Delivery incomplete: {dropped} attachments dropped").into();
    }
    let mirror_text = if text.trim().is_empty() {
        describe_media_for_mirror(&files)
    } else {
        text.trim().to_owned()
    };
    let user = ctx
        .session
        .get_session_env("AMATERAS_SESSION_USER_ID", &empty, "");
    let dest = MirrorTarget {
        platform: &target.platform,
        chat_id: &target.chat_id,
        thread_id: target.thread_id.as_deref(),
        user_id: (!user.is_empty()).then_some(user),
        session_id: None,
    };
    if host.mirror(&dest, &mirror_text) {
        result["mirrored"] = true.into();
    }
    Ok(result)
}

crate::hermes_cli::config::readers! {
    UserConfig {
        platforms => {},
        secrets,
    }
}

crate::native::patterns::compiled!(SLACK_USER_ID_PATTERN, r#"\A(?:^\s*(U[A-Z0-9]{8,})\s*$)\z"#);

crate::native::inputs::fields! {
    Args {
        action => "send",
        mentions,
        message => "",
        target => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        enabled,
    }
    Record {
        pid,
    }
    Result {
        error,
        message_id,
        success,
        thread_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    LastResult {
        media_delivered,
        success,
        warnings => [],
    }
    Raw {
        ambiguous,
    }
}

crate::native::inputs::required! {
    Result {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    DotenvState {
        present ["present"],
    }
    Result {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        error_or_warnings ["error", "warnings"],
        success_or_error ["success", "error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    UserConfig {
        platforms => {},
    }
}

crate::native::inputs::assign! {
    Extra {
        set_force_document ["force_document"],
    }
    HandlerArgs {
        set_mentions ["mentions"],
    }
    LastResult {
        set_warnings ["warnings"],
    }
    Result {
        set_delivery_unconfirmed ["delivery_unconfirmed"],
        set_error ["error"],
        set_media_dropped ["media_dropped"],
        set_mirrored ["mirrored"] => true,
        set_note ["note"],
        set_partial_success ["partial_success"] => true,
        set_success ["success"] => false,
        set_warnings ["warnings"],
    }
}

crate::native::inputs::checks! {
    Block {
        enabled_is_false ["enabled"] eq => false,
    }
    LastResult {
        has_media_delivered ["media_delivered"] truthy,
    }
}
