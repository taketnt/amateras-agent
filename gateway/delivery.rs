//! Explicit delivery plans. Only the caller may authorize or transmit them.
use super::{
    dead_targets::{classify_dead_error, DeadTargetRegistry},
    platform_registry::core_ships_platform,
};
use serde_json::{json, Value};
use std::fmt;
pub const MAX_PLATFORM_OUTPUT: usize = 4000;

pub fn is_silence_narration(content: &str) -> bool {
    let s = content.trim();
    if s.is_empty() || s.chars().count() > 64 {
        return false;
    }
    let s = s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_' | '~' | '\x60'));
    if !s.is_empty() && s.chars().all(|c| matches!(c, '🔇' | '.' | '…')) {
        return true;
    }
    let s = s.strip_prefix('(').unwrap_or(s);
    let s = s.strip_suffix(')').unwrap_or(s);
    let s = s.strip_suffix('.').unwrap_or(s);
    matches!(
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
            .as_str(),
        "silent" | "silence" | "no response" | "no reply"
    )
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeliveryTarget {
    pub platform: String,
    pub chat_id: Option<String>,
    pub thread_id: Option<String>,
    pub is_origin: bool,
    pub is_explicit: bool,
    pub unknown_platform: Option<String>,
}
impl DeliveryTarget {
    pub fn parse(raw: &str, origin: Option<&Self>) -> Self {
        let target = raw.trim();
        let local = Self {
            platform: "local".into(),
            ..Self::default()
        };
        if target.eq_ignore_ascii_case("origin") {
            return Self {
                is_origin: true,
                is_explicit: false,
                ..origin.cloned().unwrap_or(local)
            };
        }
        let mut parts = target.splitn(3, ':');
        let platform = parts.next().unwrap_or("").to_ascii_lowercase();
        if platform != "local" && !core_ships_platform(&platform) {
            return Self {
                unknown_platform: Some(target.into()),
                ..local
            };
        }
        let chat_id = parts.next().map(str::to_owned);
        Self {
            platform,
            is_explicit: chat_id.is_some(),
            chat_id,
            thread_id: parts.next().map(str::to_owned),
            ..Self::default()
        }
    }
}
impl fmt::Display for DeliveryTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_origin {
            return f.write_str("origin");
        }
        if let Some(name) = &self.unknown_platform {
            return f.write_str(name);
        }
        f.write_str(&self.platform)?;
        if self.platform != "local" {
            if let Some(chat) = self.chat_id.as_deref().filter(|s| !s.is_empty()) {
                write!(f, ":{chat}")?;
                if let Some(thread) = self.thread_id.as_deref().filter(|s| !s.is_empty()) {
                    write!(f, ":{thread}")?
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeliveryTransport {
    Native,
    Relay,
}
pub fn resolve_delivery_transport(
    platform: &str,
    native_enabled: bool,
    relay_fronts_platform: bool,
) -> Option<DeliveryTransport> {
    if !core_ships_platform(platform) {
        None
    } else if native_enabled {
        Some(DeliveryTransport::Native)
    } else if relay_fronts_platform {
        Some(DeliveryTransport::Relay)
    } else {
        None
    }
}
pub struct DeliveryRouter<'a, 'db> {
    pub dead_targets: &'a mut DeadTargetRegistry<'db>,
    pub filter_silence_narration: bool,
}
pub struct Route<'a> {
    pub native_enabled: bool,
    pub relay_fronts_platform: bool,
    pub splits_long_messages: bool,
    pub home: &'a Value,
    pub saved_output: Option<&'a str>,
}
#[derive(Debug)]
pub enum DeliveryPlan {
    Local {
        relative_path: String,
        markdown: String,
    },
    Platform {
        transport: DeliveryTransport,
        platform: String,
        chat_id: String,
        content: String,
        metadata: Value,
    },
    Filtered,
    DeadTarget,
}
fn safe_component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
pub fn local_output(
    content: &str,
    job_id: Option<&str>,
    job_name: Option<&str>,
    timestamp: &str,
    metadata: &Value,
) -> Result<DeliveryPlan, String> {
    let id = job_id.unwrap_or("misc");
    if !safe_component(id) || !safe_component(timestamp) {
        return Err("invalid output identity".into());
    }
    let title = job_name.unwrap_or("Delivery Output");
    let mut markdown = format!("# {title}\n\n**Timestamp:** {timestamp}");
    if let Some(job) = job_id {
        markdown.push_str(&format!("\n**Job ID:** {job}"))
    }
    if let Some(m) = metadata.as_object() {
        for (key, v) in m {
            if matches!(
                key.as_str(),
                "profile" | "scope_id" | "thread_id" | "platform" | "job_name"
            ) {
                if let Some(s) = v.as_str() {
                    markdown.push_str(&format!("\n**{key}:** {s}"))
                }
            }
        }
    }
    markdown.push_str("\n\n---\n\n");
    markdown.push_str(content);
    Ok(DeliveryPlan::Local {
        relative_path: format!("cron/output/{id}/{timestamp}.md"),
        markdown,
    })
}
pub fn full_output_path(job_id: &str, timestamp: &str) -> Option<String> {
    (safe_component(job_id) && safe_component(timestamp))
        .then(|| format!("cron/output/{job_id}_{timestamp}.txt"))
}
pub fn cap_oversized_output(
    content: &str,
    splits: bool,
    saved: Option<&str>,
) -> Result<String, String> {
    if splits || content.chars().count() <= MAX_PLATFORM_OUTPUT {
        return Ok(content.to_owned());
    }
    let path = saved
        .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
        .ok_or("save full output before truncating")?;
    let footer = format!("\n\n... [truncated, full output saved to {path}]");
    let limit = MAX_PLATFORM_OUTPUT
        .checked_sub(footer.chars().count())
        .ok_or("output reference too long")?;
    Ok(content.chars().take(limit).collect::<String>() + &footer)
}
impl DeliveryRouter<'_, '_> {
    pub fn plan(
        &self,
        target: &DeliveryTarget,
        content: &str,
        metadata: &Value,
        route: &Route<'_>,
        timestamp: &str,
    ) -> Result<DeliveryPlan, String> {
        if let Some(name) = &target.unknown_platform {
            return Err(format!("unknown_platform: {name}"));
        }
        let platform = target.platform.as_str();
        if platform == "local" {
            return local_output(
                content,
                metadata["job_id"].as_str(),
                metadata["job_name"].as_str(),
                timestamp,
                metadata,
            );
        }
        let chat = target
            .chat_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or("missing delivery chat")?;
        if self
            .dead_targets
            .is_dead(platform, chat)
            .map_err(|_| "unavailable target registry")?
        {
            return Ok(DeliveryPlan::DeadTarget);
        }
        let transport =
            resolve_delivery_transport(platform, route.native_enabled, route.relay_fronts_platform)
                .ok_or("no configured delivery adapter")?;
        let content =
            cap_oversized_output(content, route.splits_long_messages, route.saved_output)?;
        if self.filter_silence_narration
            && metadata.get("job_id").is_none()
            && is_silence_narration(&content)
        {
            return Ok(DeliveryPlan::Filtered);
        }
        let mut m = json!({});
        let keys = ["thread_id", "message_thread_id", "direct_messages_topic_id"];
        for key in keys.into_iter().chain([
            "profile",
            "user_id",
            "scope_id",
            "job_id",
            "reply_to_message_id",
        ]) {
            if let Some(v) = metadata.get(key).filter(|v| v.is_string() || v.is_number()) {
                m[key] = v.clone()
            }
        }
        if transport == DeliveryTransport::Relay && route.home["chat_id"] == chat {
            for key in ["user_id", "scope_id"] {
                if let Some(s) = route.home[key].as_str().filter(|s| !s.is_empty()) {
                    m[key] = json!(s)
                }
            }
        }
        if !keys.iter().any(|&k| m.get(k).is_some()) {
            if let Some(thread) = target.thread_id.as_deref().filter(|s| !s.is_empty()) {
                m["thread_id"] = json!(thread)
            }
        }
        Ok(DeliveryPlan::Platform {
            transport,
            platform: platform.to_owned(),
            chat_id: chat.to_owned(),
            content,
            metadata: m,
        })
    }
    /// Apply the host's receipt without replaying a partially visible payload.
    pub fn complete(
        &mut self,
        plan: &DeliveryPlan,
        receipt: &Value,
        now: f64,
    ) -> rusqlite::Result<Value> {
        let DeliveryPlan::Platform {
            platform, chat_id, ..
        } = plan
        else {
            return Ok(match plan {
                DeliveryPlan::Filtered => {
                    json!({"success":true,"filtered":"silence_narration","delivered":false})
                }
                DeliveryPlan::DeadTarget => {
                    json!({"success":false,"skipped":"dead_target","error":"target previously confirmed unreachable"})
                }
                _ => json!({"success":receipt["success"]==true}),
            });
        };
        if receipt["success"] == true {
            self.dead_targets.clear(platform, chat_id)?;
            return Ok(json!({"success":true,"message_id":receipt["message_id"]}));
        }
        let error = receipt["error"].as_str().unwrap_or("delivery failed");
        let partial = receipt["raw_response"]["partial_overflow"] == true;
        let kind = classify_dead_error(error);
        if let Some(reason) = kind.filter(|_| !partial) {
            self.dead_targets
                .mark_dead(platform, chat_id, reason, now)?;
        }
        Ok(
            json!({"success":false,"partial":partial,"error":kind.unwrap_or("delivery failed"),
            "retryable":!partial&&kind.is_none()&&receipt["retryable"]==true&&receipt["raw_response"]["permanent"]!=true}),
        )
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    DeliveryTarget {
        platform,
        chat_id => null,
        thread_id => null,
        is_origin => false,
        is_explicit => false,
        unknown_platform => null,
    }
}

pub const ORDERED_THREAD_ROUTING_KEYS: &[&str] = &[
    "thread_id",
    "message_thread_id",
    "direct_messages_topic_id",
    "telegram_direct_messages_topic_id",
];

crate::native::inputs::fields! {
    @module option_inputs;
    SendMetadata {
        telegram_reply_to_message_id,
    }
}

crate::native::inputs::assign! {
    SendMetadata {
        set_telegram_dm_topic_created_for_send ["telegram_dm_topic_created_for_send"] => true,
        set_telegram_dm_topic_reply_fallback ["telegram_dm_topic_reply_fallback"] => true,
        set_thread_id ["thread_id"],
    }
}

crate::native::inputs::checks! {
    SendMetadata {
        telegram_reply_to_message_id_is_null ["telegram_reply_to_message_id"] eq => null,
    }
}
