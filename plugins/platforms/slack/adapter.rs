//! Offline decoding for authenticated Slack payloads. The transport must authenticate
//! the Slack app, verify the installation and enforce its admission policy first.
use crate::approval::{gate::Choice, gateway_wait::Pending};
use crate::gateway::{
    approval_actor::{Actor, Authority, Scope},
    slash_access::ChatKind,
};
use serde_json::Value;
use std::{collections::HashSet, sync::mpsc::Receiver, time::Duration};

fn id(v: &Value) -> Option<&str> {
    v.as_str()
        .or_else(|| v["id"].as_str())
        .filter(|s| !s.is_empty())
}

/// Resolve the installation, which can differ from a Slack Connect message's author team.
pub fn event_team_id<'a>(body: &'a Value, installs: &'a HashSet<String>) -> Option<&'a str> {
    let event = &body["event"];
    let authorized = body["authorizations"]
        .as_array()
        .and_then(|list| list.iter().find_map(|v| id(&v["team_id"])));
    let candidates = [
        authorized,
        id(&body["team_id"]),
        id(&event["team_id"]).or_else(|| id(&event["team"])),
        id(&body["team"]),
    ];
    if installs.is_empty() {
        return candidates.into_iter().flatten().next();
    }
    candidates
        .into_iter()
        .flatten()
        .find(|s| installs.contains(*s))
        .or_else(|| {
            if installs.len() == 1 {
                installs.iter().next().map(String::as_str)
            } else {
                None
            }
        })
}

pub struct SlackAdapter {
    installs: HashSet<String>,
}
pub struct Sender {
    team: String,
    channel: String,
    user: String,
    scope: Scope,
}
impl Sender {
    pub fn workspace(&self) -> &str {
        &self.team
    }
    pub fn channel(&self) -> &str {
        &self.channel
    }
    pub fn user(&self) -> &str {
        &self.user
    }
    pub fn actor(&self) -> Actor {
        self.scope.sender(&self.user).expect("validated sender")
    }
    pub fn event_key(&self, event_id: &str) -> String {
        format!("{}:{event_id}", self.team)
    }
    /// Bind the returned Slack message timestamp to the original sender and policy.
    /// The action's value field is not used for routing.
    pub fn approval_card(
        &self,
        message_ts: &str,
        approvals: &Value,
        extra: &Value,
        timeout: Duration,
        permanent: bool,
    ) -> Result<(ApprovalCard, Receiver<Choice>), &'static str> {
        if message_ts.trim().is_empty() || timeout.is_zero() || timeout > Duration::from_secs(86400)
        {
            return Err("invalid approval lifetime or message");
        }
        let authority = Authority::new(self.scope.clone(), Some(&self.user), approvals, extra)?;
        let (pending, rx) = Pending::start(timeout, authority);
        Ok((
            ApprovalCard {
                pending,
                ts: message_ts.into(),
                team: self.team.clone(),
                channel: self.channel.clone(),
                permanent,
            },
            rx,
        ))
    }
}

pub struct ApprovalCard {
    pending: Pending,
    ts: String,
    team: String,
    channel: String,
    permanent: bool,
}

impl SlackAdapter {
    /// Provide the installation IDs verified by the calling transport.
    pub fn new(teams: &[&str]) -> Result<Self, &'static str> {
        if teams.is_empty()
            || teams.iter().any(|s| {
                !s.starts_with('T') || s.len() < 2 || !s.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        {
            return Err("invalid Slack installation");
        }
        Ok(Self {
            installs: teams.iter().map(|s| s.to_string()).collect(),
        })
    }

    fn sender(
        &self,
        team: &str,
        channel: &str,
        user: &str,
        kind: ChatKind,
    ) -> Result<Sender, &'static str> {
        if !self.installs.contains(team)
            || !user.starts_with(['U', 'W'])
            || !channel.starts_with(['D', 'C', 'G'])
            || [channel, user]
                .iter()
                .any(|s| s.len() < 2 || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err("invalid Slack sender");
        }
        let scope = Scope::new("slack", team, channel, kind)?;
        scope.sender(user)?;
        Ok(Sender {
            team: team.into(),
            channel: channel.into(),
            user: user.into(),
            scope,
        })
    }

    /// Only human messages and mentions. Do not infer an actor from text, files or forwarded content.
    pub fn message_sender(&self, body: &Value) -> Result<Sender, &'static str> {
        let e = &body["event"];
        if body["type"] != "event_callback"
            || !matches!(e["type"].as_str(), Some("message" | "app_mention"))
            || !e["bot_id"].is_null()
            || !e["bot_profile"].is_null()
            || !(e["subtype"].is_null()
                || e["subtype"] == "file_share"
                || e["subtype"] == "thread_broadcast")
        {
            return Err("unsupported Slack event");
        }
        let team = event_team_id(body, &self.installs).ok_or("unknown Slack workspace")?;
        let channel = e["channel"].as_str().ok_or("missing Slack channel")?;
        let direct = channel.starts_with('D') || e["channel_type"] == "im";
        let author = id(&e["user_team"]).or_else(|| id(&e["team"]));
        if direct && author.is_some_and(|t| !self.installs.contains(t)) {
            return Err("foreign direct message");
        }
        self.sender(
            team,
            channel,
            e["user"].as_str().ok_or("missing Slack user")?,
            if direct {
                ChatKind::Direct
            } else {
                ChatKind::Group
            },
        )
    }

    pub fn slash_sender(&self, command: &Value) -> Result<Sender, &'static str> {
        let team = command["team_id"].as_str().ok_or("missing Slack team")?;
        let channel = command["channel_id"]
            .as_str()
            .ok_or("missing Slack channel")?;
        self.sender(
            team,
            channel,
            command["user_id"].as_str().ok_or("missing Slack user")?,
            if channel.starts_with('D') {
                ChatKind::Direct
            } else {
                ChatKind::Group
            },
        )
    }

    /// Resolve a single verified Block Kit action. An unauthorized response leaves the card pending.
    pub fn handle_approval_action(
        &self,
        card: &mut ApprovalCard,
        body: &Value,
        admitted: bool,
    ) -> Result<bool, &'static str> {
        if !admitted || body["type"] != "block_actions" {
            return Err("Slack interaction not admitted");
        }
        let team = id(&body["team"])
            .or_else(|| id(&body["team_id"]))
            .ok_or("missing Slack team")?;
        let channel = body["channel"]["id"]
            .as_str()
            .ok_or("missing Slack channel")?;
        if team != card.team
            || channel != card.channel
            || body["message"]["ts"] != card.ts
            || body.get("team_id").is_some_and(|v| id(v) != Some(team))
            || body["container"]
                .get("message_ts")
                .is_some_and(|v| v != &card.ts)
            || body["container"]
                .get("channel_id")
                .is_some_and(|v| v != channel)
        {
            return Err("Slack approval card mismatch");
        }
        let user = body["user"]["id"].as_str().ok_or("missing Slack user")?;
        let sender = self.sender(
            team,
            channel,
            user,
            if channel.starts_with('D') {
                ChatKind::Direct
            } else {
                ChatKind::Group
            },
        )?;
        let [action] = body["actions"]
            .as_array()
            .ok_or("missing action")?
            .as_slice()
        else {
            return Err("expected one Slack action");
        };
        let choice = match action["action_id"].as_str() {
            Some("hermes_approve_once") => Choice::Once,
            Some("hermes_approve_session") => Choice::Session,
            Some("hermes_approve_always") if card.permanent => Choice::Always,
            Some("hermes_deny") => Choice::Deny,
            _ => return Err("unsupported Slack approval action"),
        };
        card.pending.resolve(&sender.actor(), choice)
    }
}

pub fn matches_wrong_workspace_token_errors(value: &str) -> bool {
    matches!(
        value,
        "invalid_auth"
            | "not_authed"
            | "token_revoked"
            | "account_inactive"
            | "not_in_channel"
            | "channel_not_found"
    )
}

pub const ORDERED_SLACK_PROXY_HOSTS: &[&str] =
    &["slack.com", "files.slack.com", "wss-primary.slack.com"];

pub fn matches_bool_words(value: &str) -> bool {
    matches!(
        value,
        "1" | "0" | "true" | "false" | "yes" | "no" | "on" | "off"
    )
}

pub fn lookup_slack_html_entities(key: &str) -> Option<&'static str> {
    match key {
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        _ => None,
    }
}

pub const ORDERED_TRANSIENT_UPLOAD_MARKERS: &[&str] = &[
    "rate_limited",
    "ratelimited",
    "429",
    "connection reset",
    "service unavailable",
    "temporarily unavailable",
];

pub fn matches_slack_stt_supported_exts(value: &str) -> bool {
    matches!(
        value,
        ".mp3" | ".mp4" | ".mpeg" | ".mpga" | ".m4a" | ".wav" | ".webm" | ".ogg" | ".aac" | ".flac"
    )
}

pub fn lookup_slack_audio_mime_to_ext(key: &str) -> Option<&'static str> {
    match key {
        "audio/ogg" | "audio/opus" => Some(".ogg"),
        "audio/mpeg" | "audio/mp3" => Some(".mp3"),
        "audio/wav" | "audio/x-wav" => Some(".wav"),
        "audio/webm" => Some(".webm"),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" | "audio/aac" => Some(".m4a"),
        "audio/flac" | "audio/x-flac" => Some(".flac"),
        _ => None,
    }
}

pub fn lookup_slack_ext_to_audio_mime(key: &str) -> Option<&'static str> {
    match key {
        ".mp4" | ".m4a" => Some("audio/mp4"),
        ".mp3" | ".mpeg" | ".mpga" => Some("audio/mpeg"),
        ".wav" => Some("audio/wav"),
        ".webm" => Some("audio/webm"),
        ".ogg" => Some("audio/ogg"),
        ".aac" => Some("audio/aac"),
        ".flac" => Some("audio/flac"),
        _ => None,
    }
}

crate::native::patterns::compiled!(
    SLACK_SPECIAL_MENTION_PATTERN,
    r#"(?i)<!(?:everyone|channel|here)(?:\|[^>\n]*)?>"#
);

crate::native::patterns::compiled!(
    TABLE_SEPARATOR_PATTERN,
    r#"\A(?:^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*){1,}\|?\s*$)"#
);

crate::native::patterns::compiled!(
    SLACK_MRKDWN_LINK_PATTERN,
    r#"<([a-zA-Z][a-zA-Z0-9+.\-]*:[^>|]+)(?:\|([^>]+))?>"#
);

crate::native::patterns::compiled!(SLACK_ENTITY_LABEL_PATTERN, r#"<([@#!][^>|]*)\|[^>]*>"#);

crate::native::patterns::compiled!(SLACK_INLINE_CODE_PATTERN, r#"`([^`\n]+)`"#);

crate::native::patterns::compiled!(SLACK_DATE_PATTERN, r#"<!date\^([^>|]*)(?:\|([^>]*))?>"#);

crate::native::patterns::compiled!(
    SLACK_PERMALINK_PATTERN,
    r#"https?://[^\s/]+/(archives/[A-Za-z0-9]+/p\d+)(?:\?[^\s)]*)?"#
);

crate::native::patterns::compiled!(SLACK_HTML_ENTITY_PATTERN, r#"&(amp|lt|gt);"#);

crate::native::inputs::fields! {
    Body {
        team_id,
    }
    Event {
        app_id,
        assistant_thread || {},
        blocks,
        client_msg_id,
        file || {},
        file_id,
        files,
        item || {},
        message,
        reaction || "",
        slack_changed_event_ts ["_slack_changed_event_ts"],
        subtype,
        tab,
        team,
        team_id || "",
        text => "",
        type_field ["type"],
        user_profile,
        user_team => "",
    }
    Extra {
        streaming,
    }
    Kwargs {
        blocks,
    }
    Message {
        blocks => [],
        thread_ts,
        ts => "",
    }
    Metadata {
        context_channel_id || null,
        message_id,
        source,
        thread_id,
        user_id => "",
    }
    Msg {
        attachments || [],
        blocks,
        files,
        team,
        text || "",
        ts => "",
        user => "",
        username || "bot",
    }
    Payload {
        channel || {},
        file || {},
        ok,
        team,
        team_id,
        ts,
    }
    Response {
        needed => "",
        ok,
        provided => "",
        ts,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Action {
        action_id => "",
        selected_option => {},
    }
    Block {
        elements => [],
        rows,
        text || {},
        type_field ["type"],
    }
    Data {
        bot_id => "",
        channel => {},
        error => "unknown",
        ok,
        ts,
        user_id => "",
    }
    Item {
        channel,
        message || "",
        title || "",
        ts,
        type_field ["type"],
    }
    Node {
        text,
        type_field ["type"],
        user_id => "",
    }
    Result {
        channel => {},
        messages => [],
    }
    State {
        current_model => "",
        current_provider => "",
        on_model_selected,
        providers => [],
        selected_provider_slug => "",
        stage,
    }
    Task {
        id,
        status || "in_progress",
        task_id || "task",
        title,
    }
}

pub const SLACK_ERROR_BODY_LIMIT_BYTES: usize = 8 * 1024;
pub const THREAD_ROOT_IMAGE_MAX: usize = 4;
pub const SLACK_TABLE_MAX_CHARS: usize = 20_000;
pub const SLACK_UNFURL_BLOCKS_MAX_CHARS: usize = 6000;
pub const SOCKET_TASK_CANCEL_TIMEOUT_S: f64 = 3.0;
pub const SLACK_MAX_DOCUMENT_BYTES: usize = 20 * 1024 * 1024;
pub const SLACK_DM_CACHE_MAX: usize = 5000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    AgentContext {
        context_channel_id => "",
    }
    AssistantMeta {
        channel_id => "",
        thread_ts,
    }
    Channel {
        id => "",
        is_im => false,
    }
    Context {
        channel_id,
        entities || [],
        user_id,
    }
    Ctx {
        late,
        user_id => "",
    }
    LastResult {
        ts,
    }
    PostPayload {
        error => "unknown",
        ok => true,
        ts,
    }
    PrevEntry {
        started,
    }
    Profile {
        bot_id,
        display_name,
        is_bot,
        real_name,
    }
    Provider {
        models,
        plan_line,
        slug => "",
    }
    Raw {
        prompts,
        title || "",
    }
    Scope {
        native_task_cards ["nativeTaskCards"],
    }
    UpdatedMessage {
        edited,
        ts || "",
    }
    UploadResult {
        error,
        message_id,
    }
    Value {
        channel_id,
    }
}

crate::native::inputs::required! {
    Asker {
        team_id,
        user_id,
    }
    Att {
        fallback,
    }
    Context {
        channel_id,
    }
    Ctx {
        posts,
        response_url,
    }
    Data {
        channel,
    }
    EnvelopeTeam {
        id,
    }
    Fields {
        team_id,
    }
    InfoResp {
        file,
    }
    Metadata {
        channel_id,
        team_id,
        thread_id,
        thread_ts,
    }
    Node {
        user_id,
    }
    Provider {
        plan_line,
    }
    SlashCtx {
        posts,
    }
    State {
        chat_id,
    }
    Stream {
        ts,
    }
    Synthetic {
        channel,
    }
    Team {
        id,
    }
    UploadResult {
        error,
    }
    Value {
        channel_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ErrStr {
        rate_limited ["rate_limited"],
        ratelimited ["ratelimited"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Ch {
        name_or_name_normalized ["name", "name_normalized"],
    }
    Event {
        app_context_or_context ["app_context", "context"],
        bot_id_or_bot_profile_or_subtype ["bot_id", "bot_profile", "subtype"],
        channel_id_or_channel ["channel_id", "channel"],
        channel_or_channel_id ["channel", "channel_id"],
        context_or_app_context ["context", "app_context"],
        team_or_team_id ["team", "team_id"],
        user_or_user_id ["user", "user_id"],
    }
    First {
        thread_ts_or_ts ["thread_ts", "ts"],
    }
    Md {
        thread_id_or_thread_ts ["thread_id", "thread_ts"],
        user_id_or_sender_id ["user_id", "sender_id"],
    }
    Metadata {
        thread_id_or_thread_ts ["thread_id", "thread_ts"],
    }
    Payload {
        team_id_or_team ["team_id", "team"],
    }
    Result {
        message_ts_or_ts ["message_ts", "ts"],
        ts_or_message_ts ["ts", "message_ts"],
    }
    Task {
        id_or_task_id ["id", "task_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Active {
        team_id => "",
        thread_ts => "",
    }
    Asker {
        late,
    }
    AssistantMeta {
        team_id => "",
    }
    AssistantThread {
        channel_id,
        context,
        team_id || "",
        thread_ts,
        user_id,
    }
    Att {
        fields => [],
        footer => "",
        from_url => "",
        is_msg_unfurl,
        text => "",
        title => "",
        title_link => "",
    }
    Ch {
        is_im,
        name,
        name_normalized,
        user => "",
    }
    Child {
        elements => [],
        type_field ["type"] => "",
    }
    Command {
        channel_id => "",
        command || "",
        response_url,
        team_id => "",
        user_id => "",
    }
    Ctx {
        team_id => "",
    }
    Edited {
        ts || "",
    }
    El {
        channel_id,
        message_ts,
        type_field ["type"] => "",
    }
    Elem {
        elements => [],
        language => "",
        style,
        type_field ["type"] => "",
    }
    Element {
        type_field ["type"] => "",
    }
    Entity {
        type_field ["type"] || "",
        value,
    }
    EnvelopeTeam {
        id,
    }
    Event {
        item_user || "",
    }
    Fb {
        ok => true,
        ts,
    }
    FileObj {
        mimetype => "",
        name || "",
        shares || {},
        subtype || "",
        timestamp,
        user => "",
        user_team,
    }
    First {
        thread_ts,
        ts,
        user || "",
    }
    InfoResp {
        error,
        file || {},
        ok,
    }
    Md {
        expect_edits,
        interim_send ["_interim_send"],
        notify,
        sender_id,
        thread_id,
        thread_ts,
        user_id,
    }
    Parent {
        ts => "",
    }
    Root {
        attachments,
        files,
        text || "",
    }
    Selected {
        value => "",
    }
    Share {
        thread_ts || "",
        ts,
    }
    Stream {
        base => 0,
        draft_id,
        sent => "",
        started => 0,
    }
    Streaming {
        progress,
    }
    Team {
        id,
    }
    TextObj {
        text || "",
    }
    User {
        is_bot,
        is_workflow_bot,
        profile => {},
        real_name,
    }
}

crate::native::inputs::edits! {
    RetryKwargs {
        pop_blocks remove ["blocks"] => null,
    }
    Synthetic {
        pop_thread_ts remove ["thread_ts"] => null,
    }
}

crate::native::inputs::assign! {
    Btn {
        set_action_id ["action_id"],
        set_style ["style"],
        set_value ["value"],
    }
    FallbackEvent {
        set_thread_ts ["thread_ts"],
    }
    Kwargs {
        set_blocks ["blocks"],
        set_markdown_text ["markdown_text"],
        set_reply_broadcast ["reply_broadcast"] => true,
        set_thread_ts ["thread_ts"],
    }
    Metadata {
        set_channel_id ["channel_id"],
        set_team_id ["team_id"],
        set_thread_ts ["thread_ts"],
    }
    NormalizedEvent {
        set_slack_changed_event_ts ["_slack_changed_event_ts"],
    }
    PostKwargs {
        set_thread_ts ["thread_ts"],
    }
    Result {
        set_warnings ["warnings"],
    }
    RetryKwargs {
        set_blocks ["blocks"] => [],
    }
    StartKwargs {
        set_markdown_text ["markdown_text"],
        set_recipient_team_id ["recipient_team_id"],
        set_recipient_user_id ["recipient_user_id"],
    }
    State {
        set_selected_provider_slug ["selected_provider_slug"],
        set_stage ["stage"],
    }
    Stream {
        set_sent ["sent"],
    }
    Synthetic {
        set_channel ["channel"],
        set_channel_type ["channel_type"],
        set_team ["team"],
        set_thread_ts ["thread_ts"],
        set_user_team ["user_team"],
    }
    TextObj {
        set_emoji ["emoji"] => true,
    }
    UpdateKwargs {
        set_blocks ["blocks"],
    }
}

crate::native::inputs::checks! {
    Att {
        has_is_msg_unfurl ["is_msg_unfurl"] truthy,
    }
    Block {
        type_is_section ["type"] eq => "section",
    }
    Ch {
        has_is_im ["is_im"] truthy,
    }
    Command {
        has_response_url ["response_url"] truthy,
    }
    Context {
        has_channel_id ["channel_id"] truthy,
    }
    Data {
        has_ok ["ok"] truthy,
    }
    Event {
        channel_type_is_im ["channel_type"] eq => "im",
        channel_type_is_mpim ["channel_type"] eq => "mpim",
        has_app_id ["app_id"] truthy,
        has_bot_id ["bot_id"] truthy,
        has_bot_profile ["bot_profile"] truthy,
        has_client_msg_id ["client_msg_id"] truthy,
        subtype_is_bot_message ["subtype"] eq => "bot_message",
        subtype_is_message_changed ["subtype"] eq => "message_changed",
        tab_is_not_messages ["tab"] ne => "messages",
    }
    InfoResp {
        has_ok ["ok"] truthy,
    }
    Item {
        type_is_not_message ["type"] ne => "message",
    }
    Kwargs {
        has_blocks ["blocks"] truthy,
    }
    Md {
        has_expect_edits ["expect_edits"] truthy,
        has_interim_send ["_interim_send"] truthy,
    }
    Metadata {
        has_thread_id ["thread_id"] truthy,
        has_thread_ts ["thread_ts"] truthy,
    }
    Payload {
        has_ok ["ok"] truthy,
        ok_is_false ["ok"] eq => false,
    }
    Provider {
        has_models ["models"] truthy,
    }
    Response {
        ok_is_false ["ok"] eq => false,
    }
    State {
        stage_is_model ["stage"] eq => "model",
    }
    UploadResult {
        has_error ["error"] truthy,
    }
}

crate::native::inputs::normalized! {
    FileObj {
        name_strip ["name"] trim false true => "",
        name_strip_lower ["name"] trim_lower false true => "",
        subtype_strip_lower ["subtype"] trim_lower false true => "",
    }
    Item {
        message_strip ["message"] trim true true => "",
        title_strip ["title"] trim true true => "",
    }
    Msg {
        text_strip ["text"] trim false true => "",
    }
    Raw {
        title_strip ["title"] trim true true => "",
    }
    Root {
        text_strip ["text"] trim false true => "",
    }
    TextObj {
        text_strip ["text"] trim false true => "",
    }
}
