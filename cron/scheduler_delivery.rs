//! Cron routing and ordered delivery for the enabled platform adapters.
use super::{
    delivery_outcome::{Routing, Target},
    delivery_queue::{DeliveryEvent, DeliveryQueue, WaitOptions},
    executions::Ledger,
    jobs_normalize::{truthy, value_text},
    scheduler_delivery_media::{send_media_via_adapter, MediaAdapter},
    scheduler_delivery_origin::stamp_origin_discriminators,
    scheduler_delivery_room::{
        deliver_to_room, parse_room_deliver_token, RoomDelivery, ROOM_PLATFORM,
    },
    scheduler_delivery_standalone::{
        deliver_standalone, LiveRejection, StandaloneRequest, StandaloneSender,
    },
    scheduler_delivery_unloaded::{self as unloaded, Registration},
};
use serde_json::{json, Map, Value};
use std::{path::PathBuf, time::Duration};

/// Snapshot only the fields needed by execution_identity::with_cron_execution.
pub fn snapshot_delivery_job(job: &Value) -> Value {
    let id = value_text(&job["id"]);
    let name = if truthy(&job["name"]) {
        value_text(&job["name"])
    } else {
        id.clone()
    };
    let mut snapshot = json!({"id":id,"name":name});
    for key in ["deliver", "origin"] {
        if let Some(v) = job.get(key) {
            snapshot[key] = v.clone();
        }
    }
    snapshot
}
pub fn normalize_deliver_value(value: &Value) -> String {
    match value {
        Value::Null => "local".into(),
        Value::Array(items) => {
            let parts = items
                .iter()
                .map(|x| value_text(x).trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>();
            if parts.is_empty() {
                "local".into()
            } else {
                parts.join(",")
            }
        }
        Value::String(s) if s.is_empty() => "local".into(),
        v => value_text(v),
    }
}
pub fn delivery_lane_value(job: &Value, for_failure: bool) -> String {
    let fail = &job["failure_deliver"];
    normalize_deliver_value(
        if for_failure && !fail.is_null() && !value_text(fail).trim().is_empty() {
            fail
        } else {
            &job["deliver"]
        },
    )
}
fn id(v: &Value) -> Option<String> {
    truthy(v).then(|| value_text(v))
}
fn origin(job: &Value) -> Option<Target> {
    let o = &job["origin"];
    let platform = o["platform"].as_str()?.to_ascii_lowercase();
    if platform.is_empty() || platform == "api_server" {
        return None;
    }
    Some(Target {
        platform,
        chat_id: id(&o["chat_id"])?,
        thread_id: id(&o["thread_id"]),
    })
}
pub fn target_matches_origin(job: &Value, target: &Target) -> bool {
    origin(job).is_some_and(|o| {
        o.platform.eq_ignore_ascii_case(&target.platform)
            && o.chat_id == target.chat_id
            && (o.thread_id.is_none() || o.thread_id == target.thread_id)
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    Broadcast,
    Explicit,
    Home,
    OriginFallback,
    Origin,
}
impl Provenance {
    fn rank(self) -> u8 {
        match self {
            Self::Broadcast => 0,
            Self::Explicit => 1,
            Self::Home | Self::OriginFallback => 2,
            Self::Origin => 3,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub target: Target,
    pub source: Provenance,
}
#[derive(Debug, Default)]
pub struct Resolved {
    pub targets: Vec<Destination>,
    pub skipped: Vec<String>,
}
impl Resolved {
    fn insert(&mut self, entry: Destination) {
        if let Some(prior) = self.targets.iter_mut().find(|v| v.target == entry.target) {
            if entry.source.rank() > prior.source.rank() {
                prior.source = entry.source
            }
        } else {
            self.targets.push(entry)
        }
    }
    fn skip(&mut self, msg: String) {
        if !self.skipped.contains(&msg) {
            self.skipped.push(msg)
        }
    }
}
/// Environment overrides are read by the configuration owner. A chat
/// override must not inherit a thread from a different configured chat.
pub fn home_target(
    platform: &str,
    config: &Value,
    env_chat: Option<&str>,
    env_thread: Option<&str>,
) -> Option<Target> {
    let chat = env_chat.map(str::trim).filter(|s| !s.is_empty());
    let home = unloaded::saved_home_channel(config, platform);
    let chat_id = chat.map(str::to_owned).or_else(|| id(&home?["chat_id"]))?;
    let thread_id = env_thread
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if chat.is_none() {
                id(&home?["thread_id"])
            } else {
                None
            }
        });
    Some(Target {
        platform: platform.to_ascii_lowercase(),
        chat_id,
        thread_id,
    })
}

pub struct Routes<'a> {
    pub registry: &'a dyn Registration,
    pub loaded: &'a [String],
    /// Effective home targets in plugin registration order.
    pub homes: &'a [Target],
    pub saved: &'a Value,
    /// Shared relay registration only authorizes this exact tuple.
    pub shared: &'a [Target],
}
impl Routes<'_> {
    fn loaded(&self, name: &str) -> bool {
        self.loaded.iter().any(|p| p.eq_ignore_ascii_case(name))
    }
    fn home(&self, name: &str) -> Option<&Target> {
        self.homes
            .iter()
            .find(|t| t.platform == name && !t.chat_id.is_empty())
    }
    fn home_names(&self) -> Vec<String> {
        let mut names = vec![];
        for t in self.homes {
            if unloaded::selected(&t.platform)
                && self.loaded(&t.platform)
                && !t.chat_id.is_empty()
                && !names.contains(&t.platform)
            {
                names.push(t.platform.clone())
            }
        }
        names.sort_by_key(|name| name != "slack");
        names
    }
    fn absent(&self) -> Vec<String> {
        unloaded::unloaded_home_platforms(self.saved, |n| self.loaded(n))
    }
    fn stale(&self, o: &Target) -> bool {
        o.platform == "slack"
            && o.thread_id.is_some()
            && self.home("slack").is_some_and(|h| h.chat_id == o.chat_id)
    }
    fn single(
        &self,
        job: &Value,
        part: &str,
        broadcast: bool,
        out: &mut Resolved,
    ) -> Option<Destination> {
        if part == "local" {
            return None;
        }
        if let Some(room) = parse_room_deliver_token(part) {
            if room.is_empty() {
                out.skip("malformed room delivery target".into());
                return None;
            }
            return Some(Destination {
                target: Target {
                    platform: ROOM_PLATFORM.into(),
                    chat_id: room.into(),
                    thread_id: None,
                },
                source: Provenance::Explicit,
            });
        }
        let origin = origin(job);
        let mut destination = if part == "origin" {
            if let Some(mut t) = origin {
                if self.stale(&t) {
                    t.thread_id = self.home("slack").and_then(|h| h.thread_id.clone())
                }
                Destination {
                    target: t,
                    source: Provenance::Origin,
                }
            } else {
                let mut names = self.home_names();
                let absent = self.absent();
                names.extend(absent.iter().cloned());
                names.sort_by_key(|n| n != "slack");
                for name in names {
                    if absent.contains(&name) {
                        out.skip(unloaded::unloaded_home_error(&name, ""));
                        continue;
                    }
                    if let Some(home) = self.home(&name) {
                        return Some(Destination {
                            target: home.clone(),
                            source: Provenance::OriginFallback,
                        });
                    }
                }
                return None;
            }
        } else if let Some((platform, reference)) = part.split_once(':') {
            let platform = platform.to_ascii_lowercase();
            let (chat_id, mut thread_id) =
                match unloaded::moved_platform_ref(self.registry, &platform, reference) {
                    Ok(pair) if !pair.0.is_empty() => pair,
                    Ok(_) => {
                        out.skip(format!("empty chat id for {platform}"));
                        return None;
                    }
                    Err(e) => {
                        out.skip(format!("delivery target '{part}' skipped: {e}"));
                        return None;
                    }
                };
            if platform == "slack" && thread_id.is_none() {
                if let Some(o) = origin
                    .filter(|o| o.platform == platform && o.chat_id == chat_id && !self.stale(o))
                {
                    thread_id = o.thread_id
                }
            }
            Destination {
                target: Target {
                    platform,
                    chat_id,
                    thread_id,
                },
                source: Provenance::Explicit,
            }
        } else {
            let name = part.to_ascii_lowercase();
            if !unloaded::selected(&name) {
                out.skip(format!("unsupported delivery platform: {name}"));
                return None;
            }
            if let Some(home) = self.home(&name) {
                Destination {
                    target: home.clone(),
                    source: if broadcast {
                        Provenance::Broadcast
                    } else {
                        Provenance::Home
                    },
                }
            } else if let Some(o) = origin.filter(|o| o.platform == name) {
                Destination {
                    target: o,
                    source: Provenance::Broadcast,
                }
            } else {
                if !self.loaded(&name) {
                    out.skip(unloaded::unloaded_home_error(&name, ""))
                }
                return None;
            }
        };
        let target = &mut destination.target;
        target.platform.make_ascii_lowercase();
        if !unloaded::selected(&target.platform)
            || (!self.loaded(&target.platform) && !self.shared.contains(target))
        {
            out.skip(format!(
                "delivery platform unavailable: {}",
                target.platform
            ));
            return None;
        }
        Some(destination)
    }
    pub fn resolve_delivery_targets(&self, job: &Value, for_failure: bool) -> Resolved {
        let lane = delivery_lane_value(job, for_failure);
        let mut out = Resolved::default();
        for token in lane.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let broadcast = token.eq_ignore_ascii_case("all");
            if broadcast {
                unloaded::note_unloaded_homes(&self.absent(), &mut out.skipped, |_| String::new())
            }
            for part in self.expand(token) {
                if let Some(target) = self.single(job, &part, broadcast, &mut out) {
                    out.insert(target)
                }
            }
        }
        out
    }
}
impl Routing for Routes<'_> {
    fn expand(&self, token: &str) -> Vec<String> {
        if token.eq_ignore_ascii_case("all") {
            self.home_names()
        } else {
            vec![token.to_owned()]
        }
    }
    fn resolve(&self, job: &Value, candidate: Option<&str>) -> Vec<Target> {
        let mut j = snapshot_delivery_job(job);
        if let Some(token) = candidate {
            j["deliver"] = json!(token)
        }
        self.resolve_delivery_targets(&j, false)
            .targets
            .into_iter()
            .map(|v| v.target)
            .collect()
    }
}
pub fn target_mirror_eligible(job: &Value, dest: &Destination, global: bool) -> bool {
    let enabled = job["attach_to_session"].as_bool().unwrap_or(global);
    enabled
        && (target_matches_origin(job, &dest.target)
            || match dest.source {
                Provenance::Home | Provenance::OriginFallback => true,
                Provenance::Explicit => job["attach_to_session"] == true,
                _ => false,
            })
}
pub fn should_wrap_cron_response(job: &Value, config: &Value) -> bool {
    job["wrap_response"]
        .as_bool()
        .or_else(|| config["cron"]["wrap_response"].as_bool())
        .unwrap_or(true)
}
pub fn get_standalone_send_timeout(cfg: &Value) -> Duration {
    let raw = &cfg["cron"]["standalone_send_timeout_seconds"];
    Duration::from_secs(
        raw.as_u64()
            .or_else(|| raw.as_str()?.parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(60),
    )
}
fn record_verification(job: &mut Value, unverified: &[String], failed: bool) {
    for (k, v) in [
        (
            "last_delivery_unverified",
            (!unverified.is_empty()).then(|| json!(unverified)),
        ),
        ("last_delivery_queued", None),
        ("last_delivery_reached_none", failed.then_some(json!(true))),
        (
            "last_delivery_reached_none_execution_id",
            failed.then(|| job["execution_id"].clone()),
        ),
    ] {
        let value = v.unwrap_or_default();
        if job[k] != value {
            job[k] = value
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveSend {
    Confirmed(Value),
    Rejected(LiveRejection),
    /// Dispatch has started. Neither another transport nor a reconnect may replay it.
    Uncertain(String),
    Partial(String),
}
pub fn confirm_adapter_delivery(result: &Value) -> (bool, bool) {
    let confirmed = truthy(&result["success"]) && result["delivered"] != false;
    (
        confirmed,
        confirmed && result["message_id"].is_null() && !truthy(&result["raw_response"]),
    )
}
pub trait DeliveryAdapter: MediaAdapter + StandaloneSender<Self::Pinned> {
    fn live(&self) -> bool;
    fn send_live(
        &self,
        target: &Target,
        text: &str,
        metadata: &Value,
        timeout: Duration,
    ) -> LiveSend;
    fn mirror(&self, _target: &Target, _text: &str, _message_id: Option<&str>) {}
    fn open_thread(&self, _target: &Target, _name: &str) -> Option<String> {
        None
    }
    fn in_channel_supported(&self) -> bool {
        false
    }
}
pub struct Prepared {
    pub text: String,
    pub media: Vec<(PathBuf, bool)>,
}
pub trait DeliveryHost {
    type Adapter: DeliveryAdapter;
    fn adapter(&self, target: &Target) -> Result<&Self::Adapter, String>;
    fn redact(&self, text: &str) -> Result<String, String>;
    fn extract_media(&self, text: &str) -> Prepared;
    fn room(&self) -> Option<&dyn RoomDelivery> {
        None
    }
    fn warning_enabled(&self, _platform: &str) -> bool {
        true
    }
    fn persist_verification(&self, _job: &Value) {}
}
pub struct SchedulerDelivery<'a, H> {
    pub routes: Routes<'a>,
    pub config: &'a Value,
    pub host: &'a H,
    pub active_profile: &'a str,
}
fn label(t: &Target) -> String {
    format!("{}:{}", t.platform, t.chat_id)
}
impl<H: DeliveryHost> SchedulerDelivery<'_, H> {
    /// Direct execution is for the gateway. External workers call enqueue_external
    /// to avoid taking over a live platform connection.
    pub fn deliver_result(
        &self,
        job: &mut Value,
        content: &str,
        for_failure: bool,
    ) -> Option<String> {
        if !job.is_object() {
            return Some("invalid delivery job".into());
        }
        job.as_object_mut()
            .unwrap()
            .remove("_notification_all_targets_suppressed");
        let Resolved {
            targets,
            mut skipped,
        } = self.routes.resolve_delivery_targets(job, for_failure);
        if targets.is_empty() {
            let lane = delivery_lane_value(job, for_failure);
            let failure = !(lane == "local" || lane == "origin" && skipped.is_empty());
            record_verification(job, &[], failure);
            self.host.persist_verification(job);
            if !failure {
                return None;
            }
            skipped.insert(0, format!("no delivery target resolved for deliver={lane}"));
            return Some(skipped.join("; "));
        }
        let count = targets.len();
        let mut unverified = vec![];
        let mut reached = 0;
        let mut suppressed = 0;
        let name = id(&job["name"])
            .or_else(|| id(&job["id"]))
            .unwrap_or_default();
        let wrapped = if should_wrap_cron_response(job, self.config) {
            format!("Cronjob Response: {name}\n(job_id: {})\n-------------\n\n{content}\n\nTo stop or manage this job, send me a new message (e.g. \"stop reminder {name}\").",id(&job["id"]).unwrap_or_default())
        } else {
            content.to_owned()
        };
        let mut body = self.host.extract_media(&wrapped);
        let mut prepared = false;
        for dest in targets {
            let t = &dest.target;
            if for_failure && !self.host.warning_enabled(&t.platform) {
                suppressed += 1;
                continue;
            }
            if t.platform == ROOM_PLATFORM {
                let outcome = self
                    .host
                    .room()
                    .ok_or_else(|| "room store unavailable".to_owned())
                    .and_then(|room| deliver_to_room(room, job, content, &t.chat_id, for_failure));
                match outcome {
                    Ok(()) => reached += 1,
                    Err(e) => skipped.push(e),
                }
                continue;
            }
            if !prepared {
                match self.host.redact(&body.text) {
                    Ok(s) => body.text = s,
                    Err(e) => {
                        skipped.push(e);
                        break;
                    }
                }
                prepared = true;
            }
            let adapter = match self.host.adapter(t) {
                Ok(a) => a,
                Err(e) => {
                    skipped.push(e);
                    continue;
                }
            };
            let mut report = self.send_target(job, &dest, adapter, &body, content, for_failure);
            if report.reached {
                reached += 1
            }
            if report.unverified {
                unverified.push(label(t))
            }
            skipped.append(&mut report.errors)
        }
        if count == suppressed {
            job["_notification_all_targets_suppressed"] = json!(true)
        }
        record_verification(job, &unverified, !skipped.is_empty() && reached == 0);
        self.host.persist_verification(job);
        (!skipped.is_empty()).then(|| skipped.join("; "))
    }
    fn send_target(
        &self,
        job: &mut Value,
        dest: &Destination,
        adapter: &H::Adapter,
        body: &Prepared,
        raw: &str,
        for_failure: bool,
    ) -> super::scheduler_delivery_standalone::Disposition {
        use super::scheduler_delivery_standalone::Disposition;
        let mut t = dest.target.clone();
        let relay = self.routes.shared.contains(&t);
        let matches = target_matches_origin(job, &t);
        let origin = &job["origin"];
        let notify = self.config["cron"]["delivery"]["notify"] != false;
        let mirror =
            target_mirror_eligible(job, dest, self.config["cron"]["mirror_delivery"] == true);
        let force_document = raw.contains("[[as_document]]");
        let mut outcome = Disposition::default();
        if body.text.trim().is_empty() && body.media.is_empty() {
            outcome
                .errors
                .push(format!("empty delivery to {}", label(&t)));
            return outcome;
        }
        let mut meta = Map::new();
        let mut media = Map::new();
        let live = adapter.live();
        if live {
            let extra = &self.config["platforms"][&t.platform]["extra"];
            let mode = extra[&t.platform]["cron_continuable_surface"]
                .as_str()
                .or_else(|| extra["cron_continuable_surface"].as_str());
            let in_channel = mode.is_some_and(|s| s.trim().eq_ignore_ascii_case("in_channel"))
                && adapter.in_channel_supported();
            let dm = origin["chat_type"] == "dm"
                || (!truthy(&origin["chat_type"]) && t.chat_id.starts_with('D'));
            if in_channel && (matches || mirror && dm) {
                t.thread_id = None
            }
            if mirror
                && !in_channel
                && (t.thread_id.is_none()
                    || matches
                        && extra["cron_fresh_thread_per_run"] == true
                        && id(&origin["thread_id"]) == t.thread_id)
            {
                if let Ok(name) = self
                    .host
                    .redact(&id(&job["name"]).unwrap_or_else(|| value_text(&job["id"])))
                {
                    if let Some(thread) = adapter.open_thread(&t, &name) {
                        t.thread_id = Some(thread)
                    }
                }
            }
        }
        meta.insert("job_id".into(), job["id"].clone());
        if !for_failure && truthy(&job["_run_session_id"]) {
            meta.insert("session_id".into(), job["_run_session_id"].clone());
        }
        for m in [&mut meta, &mut media] {
            m.insert("notify".into(), json!(notify));
            if let Some(thread) = &t.thread_id {
                m.insert("thread_id".into(), json!(thread));
            }
            if relay {
                m.insert("profile".into(), json!(self.active_profile));
            }
        }
        stamp_origin_discriminators(
            matches,
            origin,
            relay && matches,
            id(&origin["user_id"]).as_deref(),
            &mut meta,
            &mut media,
        );
        let mut refusal = None;
        let mut message_id = None;
        let mut confirmed = false;
        if live {
            if body.text.trim().is_empty() {
                confirmed = true
            } else {
                match adapter.send_live(
                    &t,
                    body.text.trim(),
                    &Value::Object(meta),
                    Duration::from_secs(60),
                ) {
                    LiveSend::Rejected(r) => refusal = Some(r),
                    LiveSend::Uncertain(msg) => {
                        outcome.reached = true;
                        outcome.unverified = true;
                        outcome.errors.push(msg);
                        if !body.media.is_empty() {
                            outcome.errors.push(format!(
                                "{} attachment(s) not delivered to {}",
                                body.media.len(),
                                label(&t)
                            ))
                        }
                        return outcome;
                    }
                    LiveSend::Partial(msg) => {
                        outcome.errors.push(msg);
                        confirmed = true
                    }
                    LiveSend::Confirmed(result) => {
                        let (ok, gap) = confirm_adapter_delivery(&result);
                        confirmed = ok;
                        outcome.unverified = gap;
                        if !ok {
                            refusal = Some(LiveRejection {
                                error: id(&result["error"])
                                    .unwrap_or_else(|| "unconfirmed send".into()),
                                retryable: result["retryable"] == true,
                                reconnect_only: false,
                            })
                        } else {
                            message_id = id(&result["message_id"]);
                            if t.thread_id.is_some()
                                && result["raw_response"]["thread_fallback"] == true
                            {
                                outcome.errors.push(format!(
                                    "{} delivered without configured thread",
                                    label(&t)
                                ))
                            }
                        }
                    }
                }
            }
        }
        if confirmed {
            outcome.reached = true;
            if !body.media.is_empty() {
                let files: Vec<_> = body.media.iter().map(|(p, v)| (p.as_path(), *v)).collect();
                job.as_object_mut().unwrap().remove("_media_ack_lost");
                outcome.errors.extend(send_media_via_adapter(
                    adapter,
                    &t.chat_id,
                    &files,
                    Some(&Value::Object(media)),
                    job,
                    force_document,
                ));
                outcome.unverified |=
                    job.as_object_mut().unwrap().remove("_media_ack_lost") == Some(json!(true));
            }
        } else if relay {
            outcome.errors.push(
                refusal
                    .map(|r| r.error)
                    .unwrap_or_else(|| format!("relay unavailable for {}", label(&t))),
            )
        } else {
            let mut timeout = get_standalone_send_timeout(self.config);
            let mut pins = vec![];
            for (path, voice) in &body.media {
                if let Some(pin) = adapter.validate_and_pin(path) {
                    timeout = timeout.saturating_add(adapter.timeout(adapter.pinned_path(&pin)));
                    pins.push((pin, *voice))
                } else {
                    outcome
                        .errors
                        .push("attachment dropped by media path policy".to_owned())
                }
            }
            let mut result = deliver_standalone(
                adapter,
                &StandaloneRequest {
                    job_id: job["id"].as_str().unwrap_or("?"),
                    target: &t,
                    content: &body.text,
                    media: &pins,
                    notify,
                    force_document,
                    timeout,
                },
                refusal.as_ref(),
            );
            result.errors.append(&mut outcome.errors);
            outcome = result;
        }
        if mirror && outcome.reached && !outcome.unverified && outcome.errors.is_empty() {
            let clean = self.host.extract_media(raw);
            if let (Ok(name), Ok(text)) = (
                self.host
                    .redact(&id(&job["name"]).unwrap_or_else(|| value_text(&job["id"]))),
                self.host.redact(clean.text.trim()),
            ) {
                adapter.mirror(
                    &t,
                    &format!("[Cron delivery: {name}]\n{text}"),
                    message_id.as_deref(),
                )
            }
        }
        outcome
    }
    pub fn drain(
        &self,
        queue: &mut DeliveryQueue,
        limit: usize,
        settle: impl FnMut(&mut DeliveryQueue, DeliveryEvent),
    ) -> rusqlite::Result<usize> {
        queue.drain(limit, None, |j, c, f| self.deliver_result(j, c, f), settle)
    }
    pub fn enqueue_external(
        &self,
        queue: &mut DeliveryQueue,
        ledger: &Ledger,
        job: &mut Value,
        content: &str,
        options: WaitOptions,
    ) -> rusqlite::Result<Option<String>> {
        let targets = self
            .routes
            .resolve_delivery_targets(job, options.for_failure)
            .targets;
        if targets.iter().all(|t| t.target.platform == ROOM_PLATFORM) {
            return Ok(self.deliver_result(job, content, options.for_failure));
        }
        let Some(execution_id) = id(&job["execution_id"]) else {
            return Ok(Some("external delivery requires an execution id".into()));
        };
        let error = queue.enqueue_and_wait(&execution_id, job, content, options, |id| {
            let _ = ledger.touch_execution_progress(id);
        })?;
        if queue
            .get_status(&execution_id)?
            .is_some_and(|s| s.status == "suppressed")
        {
            job["_notification_all_targets_suppressed"] = json!(true)
        }
        Ok(error)
    }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "_AMATERAS_CRON_EXTERNAL_WORKER",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    Cfg {
        cron_mirror_delivery ["cron", "mirror_delivery"] => false,
        cron_standalone_send_timeout_seconds ["cron", "standalone_send_timeout_seconds"] => 60,
    }
    CronCfg {
        delivery,
        wrap_response => true,
    }
    DeliveryCfg {
        notify => true,
    }
    UserCfg {
        cron,
    }
}

pub fn lookup_legacy_home_target_env_vars(key: &str) -> Option<&'static str> {
    match key {
        "QQBOT_HOME_CHANNEL" => Some("QQ_HOME_CHANNEL"),
        _ => None,
    }
}

pub const ORDERED_HOME_TARGET_PRIORITY: &[&str] = &[
    "matrix",
    "telegram",
    "discord",
    "slack",
    "signal",
    "mattermost",
    "sms",
    "email",
    "dingtalk",
    "feishu",
    "wecom",
    "weixin",
    "bluebubbles",
    "qqbot",
    "whatsapp",
    "whatsapp_cloud",
];

pub fn matches_known_delivery_platforms(value: &str) -> bool {
    matches!(value, "webhook")
}

pub fn lookup_thread_reply_chat_type(key: &str) -> Option<&'static str> {
    match key {
        "slack" | "matrix" | "telegram" => Some("group"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Extra {
        cron_continuable_surface,
        cron_fresh_thread_per_run => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        type_field ["type"] || "",
    }
    Job {
        attach_to_session,
        bot_chat_delivery_receipts ["_bot_chat_delivery_receipts"] => {},
        deliver => "local",
        failure_deliver,
        name,
        origin,
        run_session_id ["_run_session_id"],
        wrap_response,
    }
    Result {
        delivery,
        error,
        warnings,
    }
}

pub const LIVE_SEND_CONFIRM_TIMEOUT_SECS: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        error,
        notification_category => "result",
        reason || "not completed",
    }
    SendRawResponse {
        requested_thread_id,
        thread_fallback,
    }
    SendResult {
        error,
        filtered || "unknown",
        retryable,
    }
    Target {
        chat_id => "",
        platform => "",
        thread_id,
    }
}

crate::native::inputs::required! {
    DeliveryStatus {
        status,
    }
    Dispatch {
        abandoned,
        started,
    }
    Job {
        id,
        origin,
        wrap_response,
    }
    Origin {
        platform,
    }
    Receipt {
        message,
        status,
    }
    Result {
        error,
    }
    Target {
        chat_id,
        platform,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Connected {
        relay ["relay"],
    }
    Job {
        deliver ["deliver"],
        origin ["origin"],
    }
    SendResult {
        success ["success"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Receipt {
        error_or_reason ["error", "reason"],
    }
    SendResult {
        error_or_filtered ["error", "filtered"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        cron => {},
    }
    CronCfg {
        wrap_response => true,
    }
    DeliveryCfg {
        notify => true,
    }
    Kept {
        resolved_from ["_resolved_from"] || "",
    }
    Origin {
        chat_name,
        chat_type || "",
        scope_id,
        thread_id,
        user_id,
    }
    Refreshed {
        last_delivery_queued,
    }
    Sub {
        cron_continuable_surface,
    }
    UserCfg {
        cron,
    }
}

crate::native::inputs::edits! {
    Job {
        pop_bot_chat_delivery_receipts remove ["_bot_chat_delivery_receipts"] => null,
        pop_delivery_reached_none remove ["_delivery_reached_none"] => null,
        setdefault_bot_chat_delivery_receipts insert ["_bot_chat_delivery_receipts"] => {},
    }
}

crate::native::inputs::assign! {
    Dispatch {
        set_abandoned ["abandoned"],
        set_started ["started"] => true,
    }
    Job {
        set_delivery_reached_none ["_delivery_reached_none"],
        set_last_delivery_queued ["last_delivery_queued"],
        set_notification_all_targets_suppressed ["_notification_all_targets_suppressed"] => true,
    }
    Kept {
        set_resolved_from ["_resolved_from"],
    }
    MediaMetadata {
        set_thread_id ["thread_id"],
    }
    RoutedMediaMetadata {
        set_relay_logical_platform ["_relay_logical_platform"],
        set_scope_id ["scope_id"],
        set_user_id ["user_id"],
    }
    RouteMetadata {
        set_profile ["profile"],
        set_thread_id ["thread_id"],
    }
    Snapshot {
        set_deliver ["deliver"],
        set_origin ["origin"],
    }
    Target {
        set_resolved_from ["_resolved_from"],
    }
}

crate::native::inputs::checks! {
    Job {
        attach_to_session_is_true ["attach_to_session"] eq => true,
    }
    Result {
        delivery_is_uncertain ["delivery"] eq => "uncertain",
    }
}

crate::native::inputs::normalized! {
    Info {
        type_field_lower ["type"] lower true true => "",
    }
    Origin {
        chat_type_lower ["chat_type"] lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        scheduler_delivery_media::{MediaRequest, MediaResult},
        scheduler_delivery_standalone::SendResult,
        scheduler_delivery_unloaded::PlatformRef,
    };
    use super::*;
    use rusqlite::Connection;
    use std::{
        cell::{Cell, RefCell},
        path::Path,
    };
    struct Registry;
    impl Registration for Registry {
        fn parse(&self, _: &str, _: &str) -> Result<Option<PlatformRef>, String> {
            Ok(None)
        }
        fn validate(&self, _: &str, _: &str, fallback: PlatformRef) -> Result<PlatformRef, String> {
            Ok(fallback)
        }
    }
    fn routes<'a>(homes: &'a [Target], loaded: &'a [String]) -> Routes<'a> {
        Routes {
            registry: &Registry,
            loaded,
            homes,
            saved: &Value::Null,
            shared: &[],
        }
    }
    fn slack(chat: &str, thread: Option<&str>) -> Target {
        Target {
            platform: "slack".into(),
            chat_id: chat.into(),
            thread_id: thread.map(String::from),
        }
    }
    #[test]
    fn snapshot_contains_only_delivery_context() {
        let mut j = json!({"id":42,"origin":{"scope_id":"saved"},"deliver":["slack:C"],"other":"secret","failure_deliver":"line"});
        let snapshot = snapshot_delivery_job(&j);
        j["origin"]["scope_id"] = json!("changed");
        assert_eq!(
            snapshot,
            json!({"id":"42","name":"42","origin":{"scope_id":"saved"},"deliver":["slack:C"]})
        );
    }
    #[test]
    fn deduplicate_origin_and_do_not_inherit_stale_slack_threads() {
        let homes = [slack("C", Some("home"))];
        let loaded = ["slack".to_string()];
        let router = routes(&homes, &loaded);
        let mut job = json!({"origin":{"platform":"slack","chat_id":"C","thread_id":"old"},"deliver":"all,slack,origin,slack:C","failure_deliver":"local"});
        let out = router.resolve_delivery_targets(&job, false);
        assert_eq!(out.targets.len(), 2);
        assert_eq!(out.targets[0].source, Provenance::Origin);
        assert_eq!(out.targets[0].target, homes[0]);
        assert_eq!(out.targets[1].target.thread_id, None);
        assert!(router
            .resolve_delivery_targets(&job, true)
            .targets
            .is_empty());
        job["origin"]["chat_id"] = json!("other");
        job["deliver"] = json!("slack:other,origin");
        let out = router.resolve_delivery_targets(&job, false);
        assert_eq!(out.targets.len(), 1);
        assert_eq!(out.targets[0].target, slack("other", Some("old")));
    }
    #[test]
    fn no_unselected_platform_and_exact_shared_match_only() {
        let shared = [slack("chat", Some("thread"))];
        let mut router = routes(&[], &[]);
        router.shared = &shared;
        let out = router.resolve_delivery_targets(
            &json!({"deliver":"slack:chat,slack:chat:thread,unknown:x,room:daily@team"}),
            false,
        );
        assert_eq!(out.targets.len(), 2);
        assert_eq!(out.skipped.len(), 2);
        assert_eq!(out.targets[0].target, shared[0]);
        assert_eq!(out.targets[1].target.platform, "room");
    }
    #[test]
    fn overriding_home_drops_previously_configured_thread() {
        let cfg = json!({"slack":{"home_channel":{"chat_id":"old","thread_id":"old-thread"}}});
        assert_eq!(
            home_target("slack", &cfg, Some("new"), None),
            Some(slack("new", None))
        );
        assert_eq!(
            home_target("slack", &cfg, None, None),
            Some(slack("old", Some("old-thread")))
        );
    }
    struct Mock {
        live: LiveSend,
        metadata: RefCell<Vec<Value>>,
        fallback: Cell<u32>,
        media: Cell<u32>,
    }
    impl MediaAdapter for Mock {
        type Pinned = PathBuf;
        fn validate_and_pin(&self, path: &Path) -> Option<PathBuf> {
            Some(path.to_owned())
        }
        fn pinned_path<'a>(&self, p: &'a PathBuf) -> &'a Path {
            p
        }
        fn send_audio(&self, _: &Path, _: bool) -> bool {
            false
        }
        fn timeout(&self, _: &Path) -> Duration {
            Duration::from_secs(5)
        }
        fn send_pinned(&self, _: &PathBuf, r: MediaRequest<'_>) -> MediaResult {
            assert_eq!(r.metadata.unwrap()["scope_id"], "scope");
            self.media.set(self.media.get() + 1);
            MediaResult::Sent
        }
    }
    impl StandaloneSender<PathBuf> for Mock {
        fn send(&self, _: &StandaloneRequest<'_, PathBuf>) -> SendResult {
            self.fallback.set(self.fallback.get() + 1);
            SendResult::Delivered { warnings: vec![] }
        }
    }
    impl DeliveryAdapter for Mock {
        fn live(&self) -> bool {
            true
        }
        fn send_live(&self, _: &Target, _: &str, metadata: &Value, _: Duration) -> LiveSend {
            self.metadata.borrow_mut().push(metadata.clone());
            self.live.clone()
        }
    }
    impl DeliveryHost for Mock {
        type Adapter = Self;
        fn adapter(&self, _: &Target) -> Result<&Self, String> {
            Ok(self)
        }
        fn redact(&self, text: &str) -> Result<String, String> {
            Ok(text.to_owned())
        }
        fn extract_media(&self, text: &str) -> Prepared {
            Prepared {
                text: text.to_owned(),
                media: vec![("example.png".into(), false)],
            }
        }
        fn warning_enabled(&self, _: &str) -> bool {
            false
        }
    }
    fn mock(live: LiveSend) -> Mock {
        Mock {
            live,
            metadata: RefCell::new(vec![]),
            fallback: Cell::new(0),
            media: Cell::new(0),
        }
    }
    fn job() -> Value {
        json!({"id":"j","execution_id":"e","deliver":"origin","origin":{"scope_id":"scope","platform":"slack","chat_id":"C","thread_id":"T"},"wrap_response":false})
    }
    #[test]
    fn queue_handoff_and_scope_for_both_text_and_attachments() {
        let host = mock(LiveSend::Confirmed(
            json!({"success":true,"message_id":"m"}),
        ));
        let loaded = ["slack".into()];
        let scheduler = SchedulerDelivery {
            routes: routes(&[], &loaded),
            config: &Value::Null,
            host: &host,
            active_profile: "default",
        };
        let mut q = DeliveryQueue::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let ledger = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let wait = WaitOptions {
            timeout: Duration::ZERO,
            ..Default::default()
        };
        assert_eq!(
            scheduler
                .enqueue_external(&mut q, &ledger, &mut job(), "msg", wait)
                .unwrap(),
            None
        );
        assert!(host.metadata.borrow().is_empty());
        assert_eq!(
            scheduler
                .drain(&mut q, 10, |_, event| assert_eq!(
                    event.status.status,
                    "delivered"
                ))
                .unwrap(),
            1
        );
        assert_eq!(
            scheduler.drain(&mut q, 10, |_, _| unreachable!()).unwrap(),
            0
        );
        assert_eq!(host.metadata.borrow()[0]["scope_id"], "scope");
        assert_eq!(host.metadata.borrow()[0]["thread_id"], "T");
        assert_eq!(host.media.get(), 1);
        assert_eq!(host.fallback.get(), 0);
    }
    #[test]
    fn uncertain_does_not_fall_back_and_suppressed_notices_do_not_send() {
        let host = mock(LiveSend::Uncertain("timeout".into()));
        let loaded = ["slack".into()];
        let scheduler = SchedulerDelivery {
            routes: routes(&[], &loaded),
            config: &Value::Null,
            host: &host,
            active_profile: "default",
        };
        let mut j = job();
        assert!(scheduler.deliver_result(&mut j, "msg", false).is_some());
        assert_eq!(j["last_delivery_unverified"], json!(["slack:C"]));
        assert_eq!(host.media.get(), 0);
        assert_eq!(host.fallback.get(), 0);
        assert!(scheduler.deliver_result(&mut j, "alert", true).is_none());
        assert_eq!(j["_notification_all_targets_suppressed"], true);
        assert_eq!(host.metadata.borrow().len(), 1);
    }
}
