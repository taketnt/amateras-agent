//! Gateway intake. Trust, routing provenance and command access are supplied by the authenticated host.
pub use super::run_inbound_reaped::{evict_if_reaped, evict_reaped_agent_off_loop};
pub use super::run_inbound_unauthorized::{
    pairing_code_reply, pairing_rate_limited_reply, unauthorized_owner_hint,
};
use super::{
    inbound_reply_context::{reply_pointer, MarkerStore},
    platform_registry::core_ships_platform,
    run_inbound_hooks::pre_gateway_dispatch_hook,
    run_inbound_media::{record_vision_note, unavailable_attachment},
    run_inbound_native_media::{
        consume_native_media, route_inbound_native_media, settle_video_kind, InputModes,
    },
    run_inbound_transcription::{
        pending_event_audio_paths, transcribe_pending_audio_event_once, SpeechInput,
        TranscriptCache,
    },
    session_state::SessionState,
};
use serde_json::{json, Value};
use std::sync::Arc;
#[derive(Default)]
pub struct Admission {
    pub internal: bool,
    pub fifo_only: bool,
    pub executing: bool,
    pub replay: bool,
    pub restoring: bool,
    pub slack_ignored: bool,
    pub authorized: bool,
    pub bot_admitted: bool,
    pub dm_behavior: String,
    pub paused: bool,
    pub muted: bool,
    pub allowed_control: bool,
    pub prompt_owner: bool,
    pub blocking_approval: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intake {
    Drop,
    RejectedRoute,
    StartupQueue,
    OfferPairing,
    Decline,
    ReportIgnored,
    Pause,
    CheckPending,
    Proceed,
}
pub fn admit_event(event: &mut Value, a: &Admission, hooks: &[Value]) -> Intake {
    let src = &event["source"];
    let platform = src["platform"].as_str().unwrap_or_default();
    if src["profile_route_rejected"] == true
        || !(core_ships_platform(platform) || platform == "local")
    {
        return Intake::RejectedRoute;
    }
    if a.internal {
        return Intake::Proceed;
    }
    if platform == "slack" && a.slack_ignored {
        return Intake::Drop;
    }
    if a.restoring && !a.replay && !a.executing {
        return Intake::StartupQueue;
    }
    if a.fifo_only {
        return Intake::Proceed;
    }
    if !pre_gateway_dispatch_hook(event, a.executing, hooks) {
        return Intake::Drop;
    }
    let src = &event["source"];
    if !a.authorized {
        if src["user_id"].is_null() || src["chat_type"] != "dm" || src["is_bot"] == true {
            return Intake::Drop;
        }
        return match a.dm_behavior.as_str() {
            "pair" => Intake::OfferPairing,
            "decline" => Intake::Decline,
            _ => Intake::ReportIgnored,
        };
    }
    if src["is_bot"] == true && !a.bot_admitted {
        return Intake::Drop;
    }
    Intake::Proceed
}
pub fn handle_message(
    event: &mut Value,
    state: &SessionState,
    a: &Admission,
    hooks: &[Value],
) -> Intake {
    let outcome = admit_event(event, a, hooks);
    if outcome != Intake::Proceed || a.internal {
        return outcome;
    }
    let running = state.turn.agent.is_some();
    let pending = (state.persistent.update_prompt_pending && a.prompt_owner) || a.blocking_approval;
    if a.paused && !(a.allowed_control || running || pending) {
        return if a.muted || !event["_heartbeat_session_id"].is_null() {
            Intake::Drop
        } else {
            Intake::Pause
        };
    }
    if !a.executing && !a.fifo_only && event["allow_gateway_control"] == true {
        return Intake::CheckPending;
    }
    if a.muted {
        Intake::Drop
    } else {
        Intake::Proceed
    }
}
pub fn update_prompt_reply(
    state: &mut SessionState,
    event: &Value,
    owner: bool,
    command: &str,
    recognized: bool,
    save: impl FnOnce(&str) -> bool,
) -> Option<String> {
    if !owner || !state.persistent.update_prompt_pending {
        return None;
    }
    let text = match command {
        "approve" | "yes" => "y",
        "deny" | "no" => "n",
        _ if recognized => "",
        _ => event["text"].as_str().unwrap_or("").trim(),
    };
    if text.is_empty() && !recognized {
        return None;
    }
    let saved = save(text);
    if saved || text.is_empty() {
        state.persistent.update_prompt_pending = false
    }
    if text.is_empty() {
        None
    } else if saved {
        Some("gateway.update.reply_sent".into())
    } else {
        Some("gateway.update.reply_failed".into())
    }
}
pub fn pending_reply_intercepts(
    event: &Value,
    a: &Admission,
    mut handle: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    if a.internal || a.fifo_only || a.executing || event["allow_gateway_control"] != true {
        return None;
    }
    ["update", "clarify", "slash_confirm"]
        .into_iter()
        .find_map(&mut handle)
}
fn media_nonempty(event: &Value, key: &str) -> bool {
    event[key].as_array().is_some_and(|v| !v.is_empty())
}
pub fn text_only(event: &Value) -> bool {
    event["message_type"] == "text"
        && !media_nonempty(event, "media_urls")
        && !media_nonempty(event, "media_types")
}
pub fn send_payload_as_turn(event: &mut Value) -> bool {
    let text = super::run_inbound_hooks::command_args(event).to_owned();
    if text.is_empty() && !media_nonempty(event, "media_urls") {
        return false;
    }
    event["text"] = json!(text);
    true
}
pub struct Busy<'a> {
    pub mode: &'a str,
    pub command: Option<&'a str>,
    pub command_authorized: bool,
    pub setup: bool,
    pub draining: bool,
    pub queue_during_drain: bool,
    pub active_subagents: bool,
    pub compression_active: Option<bool>,
    pub clarify_takeover: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub enum BusyAction {
    Queue,
    Merge,
    StopSetup,
    DispatchCommand,
    Deny,
    RejectDrain,
    Steer(String),
    Interrupt,
}
pub fn handle_running_session_message(event: &Value, internal: bool, b: &Busy<'_>) -> BusyAction {
    if let Some(command) = b.command {
        if !b.command_authorized {
            return BusyAction::Deny;
        }
        if command == "stop" && b.setup {
            return BusyAction::StopSetup;
        }
        return BusyAction::DispatchCommand;
    }
    if internal {
        return BusyAction::Queue;
    }
    if event["message_type"] == "photo" || b.setup {
        return BusyAction::Merge;
    }
    if b.draining {
        return if b.queue_during_drain {
            BusyAction::Queue
        } else {
            BusyAction::RejectDrain
        };
    }
    let mode = if b.clarify_takeover {
        "interrupt"
    } else {
        b.mode
    };
    if mode == "steer" && text_only(event) {
        if let Some(s) = event["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return BusyAction::Steer(s.into());
        }
    }
    if mode != "interrupt" || b.active_subagents || b.compression_active != Some(false) {
        BusyAction::Queue
    } else {
        BusyAction::Interrupt
    }
}
/// Call after the durable authority and idle command intercepts, while holding the route lock.
pub fn claim_turn(
    state: &mut SessionState,
    event: &Value,
    lease: Option<Value>,
    now: f64,
) -> Option<u64> {
    if state.turn.agent.is_some() {
        return None;
    }
    let generation = state.persistent.run_generation.checked_add(1)?;
    state.persistent.run_generation = generation;
    state.turn.agent = Some(json!({"pending":true}));
    state.turn.lease = lease;
    state.turn.event = Some(Arc::new(event.clone()));
    state.turn.started_ts = now;
    Some(generation)
}
pub fn release_turn(state: &mut SessionState, generation: u64) -> bool {
    if state.persistent.run_generation != generation || state.turn.agent.is_none() {
        return false;
    }
    if let Some(old) = state.conversation.one_turn_restore.take() {
        state.conversation.model_override = (!old.is_null()).then_some(old);
        state
            .conversation
            .sidecar_notes
            .push("The temporary model override has ended.".into());
    }
    state.turn.clear();
    true
}
#[derive(Default)]
pub struct MediaGroups {
    pub images: Vec<String>,
    pub speech: Vec<String>,
    pub audio: Vec<String>,
    pub videos: Vec<String>,
}
pub fn classify_inbound_media(event: &Value, pending_stt: bool) -> MediaGroups {
    let mut groups = MediaGroups::default();
    let kind = event["message_type"].as_str().unwrap_or_default();
    if !pending_stt {
        groups.speech = pending_event_audio_paths(event)
    }
    for (i, p) in event["media_urls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(path) = p.as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mime = event["media_types"][i]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        if mime.starts_with("image/") || (mime.is_empty() && kind == "photo") {
            groups.images.push(path.into())
        }
        if (mime.starts_with("audio/") || (mime.is_empty() && kind == "audio"))
            && matches!(kind, "audio" | "document")
        {
            groups.audio.push(path.into())
        }
        if mime.starts_with("video/") || (mime.is_empty() && kind == "video") {
            groups.videos.push(path.into())
        }
    }
    groups
}
pub trait InboundMediaHost {
    fn rehome(&self, event: &mut Value) -> bool;
    fn references(&self, event: &Value, text: &str) -> Option<(String, String)>;
    fn label_sender(&self, source: &Value, text: &str) -> String;
    fn audio_only(&self, path: &str) -> bool;
    fn visible(&self, path: &str) -> Option<String>;
    fn document_notes(&self, event: &Value, text: &str) -> String;
}
pub struct InboundInput<'a> {
    pub profile: &'a str,
    pub speech: &'a SpeechInput<'a>,
    pub markers: &'a dyn MarkerStore,
    pub native_images: bool,
    pub modes: InputModes,
    pub vision_note: Option<&'a str>,
}
pub fn prepare_inbound_message_text(
    state: &mut SessionState,
    event: &mut Value,
    input: &InboundInput<'_>,
    cache: &mut TranscriptCache,
    host: &impl InboundMediaHost,
) -> Option<String> {
    if input.speech.profile != input.profile || !host.rehome(event) {
        return None;
    }
    state.persistent.native_image_paths.clear();
    consume_native_media(state);
    let pending = event["_gateway_pending_stt_text"].as_str();
    let groups = classify_inbound_media(event, pending.is_some());
    let raw = pending.or_else(|| event["text"].as_str()).unwrap_or("");
    let (body, attached) = host.references(event, raw)?;
    let mut text = host.label_sender(&event["source"], &body);
    if let Some(channel) = event["channel_context"].as_str().filter(|s| !s.is_empty()) {
        text = format!("{channel}\n\n[New message]\n{text}")
    }
    if !groups.images.is_empty() {
        if input.native_images {
            state.persistent.native_image_paths = groups.images.clone()
        } else if let Some(note) = input.vision_note {
            let enriched = format!("{note}\n\n{text}");
            text = record_vision_note(event, &text, &enriched, &groups.images)
        }
    }
    if !groups.speech.is_empty() {
        text = transcribe_pending_audio_event_once(cache, event, input.speech, Some(&text)).0
    }
    let (audio, videos) = settle_video_kind(groups.audio, groups.videos, |p| host.audio_only(p));
    let (audio, videos) = route_inbound_native_media(state, audio, videos, input.modes);
    for (kind, paths) in [("audio file", audio), ("video", videos)] {
        for path in paths {
            let name = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("file")
                .replace(['\r', '\n'], " ");
            let location = host.visible(&path).map_or_else(
                || "File unavailable in this sandbox.".into(),
                |p| format!("Saved at: {p}. Content not inlined."),
            );
            text = format!("[User sent {kind} '{name}'. {location}]\n\n{text}");
            if host.visible(&path).is_none() {
                text = unavailable_attachment(&text, &path)
            }
        }
    }
    text = host.document_notes(event, &text);
    text.push_str(&attached);
    if let (Some(reply), Some(id)) = (
        event["reply_to_text"].as_str().filter(|s| !s.is_empty()),
        event["reply_to_message_id"]
            .as_str()
            .filter(|s| !s.is_empty()),
    ) {
        let source = &event["source"];
        let route = source["platform"]
            .as_str()
            .zip(source["chat_id"].as_str())
            .map(|(p, c)| (p, c, id));
        let pointer = reply_pointer(
            input.markers,
            input.profile,
            reply,
            event["reply_to_is_own_message"] == true,
            route,
        );
        text = format!("{pointer}\n\n{text}");
    }
    Some(text)
}

crate::hermes_cli::config::readers! {
    MsgCfg {
        model => {},
        custom_providers,
    }
    MsgModelCfg {
        context_length,
        default,
        model,
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        analysis => "",
        source_unavailable,
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    MsgCfg {
        custom_providers || [],
    }
    MsgRuntime {
        base_url || "",
    }
}

crate::native::inputs::required! {
    Rk {
        provider,
        requested_provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Qcmd {
        type_field ["type"],
    }
    Rk {
        provider,
        requested_provider,
    }
}

crate::native::inputs::checks! {
    Qcmd {
        type_is_alias ["type"] eq => "alias",
    }
    Result {
        has_source_unavailable ["source_unavailable"] truthy,
        has_success ["success"] truthy,
    }
}
