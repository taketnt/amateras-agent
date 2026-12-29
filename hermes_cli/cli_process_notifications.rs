//! Delivery is separate from starting a turn. The caller owns admission.
use crate::{
    agent::completion_notices::rendering::{
        format_process_notification, group_process_notifications, heartbeat_display_text,
        hook_wake_display_text, ProcessNotificationBatch, TimelineNotification,
        HEARTBEAT_DISPLAY_KIND, OPT_IN_WAKE_TYPES, PROCESS_COMPLETE_DISPLAY_KIND,
    },
    terminal_backends::process_registry::{ProcessHost, ProcessRegistry, RegistryResult},
    tools::process_registry_access::Caller,
};
use serde_json::Value;

pub fn owns_process_notification(
    event: &Value,
    current: &str,
    resolve: impl FnOnce(&str) -> Option<String>,
) -> bool {
    let key = event["session_key"].as_str().unwrap_or_default();
    !current.is_empty()
        && !key.is_empty()
        && (key == current || resolve(key).as_deref() == Some(current))
}

pub fn background_notifications_suppressed(config: &Value) -> bool {
    config["display"]["background_process_notifications"]
        .as_str()
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("off"))
}

#[derive(Clone, Debug)]
pub enum Pending {
    Text(String),
    GoalReminder,
    Voice(String),
    Seeded { text: String, images: Vec<String> },
    Batch(ProcessNotificationBatch),
    Timeline(TimelineNotification),
}

pub trait Delivery {
    type Claim;
    fn claim(&mut self, event: &Value, consumer: &str) -> Option<Self::Claim>;
    fn complete(&mut self, event: &Value, claim: Self::Claim);
    /// Some means this viewer is owned by the gateway, even if the FIFO is empty.
    fn gateway_admitted_turns(&mut self) -> Option<Vec<Pending>>;
}

fn timeline(text: String, display: String, kind: &str, category: &str) -> Pending {
    Pending::Timeline(TimelineNotification {
        text,
        display_text: display,
        display_kind: kind.to_owned(),
        notification_category: category.to_owned(),
    })
}

pub fn queue_notifications(
    events: impl IntoIterator<Item = (Value, String)>,
    consumer: &str,
    config: &Value,
    delivery: &mut impl Delivery,
) -> Vec<Pending> {
    let suppressed = background_notifications_suppressed(config);
    let mut claimed = Vec::new();
    for (event, text) in events {
        let Some(claim) = delivery.claim(&event, consumer) else {
            continue;
        };
        delivery.complete(&event, claim);
        let kind = event["type"].as_str().unwrap_or("completion");
        if !suppressed || OPT_IN_WAKE_TYPES.contains(&kind) {
            claimed.push((event, text));
        }
    }
    let mut queue = Vec::new();
    for mut batch in group_process_notifications(claimed) {
        if batch.notifications.len() != 1
            || batch.notifications[0].0["type"]
                .as_str()
                .unwrap_or("completion")
                == "completion"
        {
            queue.push(Pending::Batch(batch));
            continue;
        }
        let (event, text) = batch.notifications.remove(0);
        queue.push(match event["type"].as_str().unwrap_or_default() {
            "heartbeat" => timeline(
                text,
                heartbeat_display_text(&event),
                HEARTBEAT_DISPLAY_KIND,
                "result",
            ),
            "hook_wake" => timeline(
                text,
                hook_wake_display_text(&event),
                "internal_notification",
                "result",
            ),
            "async_delegation" => {
                Pending::Timeline(TimelineNotification::for_delegation(text, &event))
            }
            other => {
                let diagnostic = matches!(
                    other,
                    "watch_disabled" | "watch_overflow_tripped" | "watch_overflow_released"
                ) || event["task_failure_notice"] == true;
                let category = if diagnostic { "diagnostic" } else { "result" };
                timeline(text.clone(), text, "internal_notification", category)
            }
        });
    }
    queue
}

pub fn drain_process_notifications<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    consumer: &str,
    config: &Value,
    delivery: &mut impl Delivery,
) -> RegistryResult<Vec<Pending>> {
    if let Some(admitted) = delivery.gateway_admitted_turns() {
        return Ok(admitted);
    }
    let held = registry.drain_notifications(caller)?;
    let events = held.iter().filter_map(|event| {
        format_process_notification(event).map(|text| (event.as_ref().clone(), text))
    });
    Ok(queue_notifications(events, consumer, config, delivery))
}

pub struct Unwrapped {
    pub input: Pending,
    pub is_voice: bool,
    pub is_seeded: bool,
}

pub fn unwrap_input(
    input: Pending,
    consumed: impl Fn(&str) -> bool,
    goal: impl FnOnce() -> Option<Pending>,
    arm_adopted: impl FnOnce(&str, &[String]),
) -> Option<Unwrapped> {
    let input = match input {
        Pending::GoalReminder => goal()?,
        other => other,
    };
    let is_voice = matches!(input, Pending::Voice(_));
    let is_seeded = matches!(input, Pending::Seeded { .. });
    let input = match input {
        Pending::Batch(batch) => timeline(
            batch.render(&consumed)?,
            batch.display_text(&consumed),
            PROCESS_COMPLETE_DISPLAY_KIND,
            "result",
        ),
        Pending::Voice(text) => Pending::Text(text),
        Pending::Seeded { text, images } => {
            arm_adopted(&text, &images);
            if images.is_empty() {
                Pending::Text(text)
            } else {
                Pending::Seeded { text, images }
            }
        }
        other => other,
    };
    Some(Unwrapped {
        input,
        is_voice,
        is_seeded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Claims(usize);
    impl Delivery for Claims {
        type Claim = ();
        fn claim(&mut self, _: &Value, _: &str) -> Option<()> {
            Some(())
        }
        fn complete(&mut self, _: &Value, _: ()) {
            self.0 += 1;
        }
        fn gateway_admitted_turns(&mut self) -> Option<Vec<Pending>> {
            None
        }
    }

    #[test]
    fn suppression_acknowledges_without_replaying_consumed_events() {
        let mut claims = Claims::default();
        let rows = [
            (json!({"type":"completion","session_id":"p"}), "done".into()),
            (json!({"type":"async_delegation"}), "reply".into()),
        ];
        let off = json!({"display":{"background_process_notifications":" OFF "}});
        let queue = queue_notifications(rows.clone(), "cli", &off, &mut claims);
        assert_eq!(claims.0, 2);
        assert!(matches!(queue.as_slice(), [Pending::Timeline(_)]));
        let mut pending = queue_notifications([rows[0].clone()], "cli", &Value::Null, &mut claims);
        let item = unwrap_input(pending.remove(0), |id| id == "p", || None, |_, _| {});
        assert!(item.is_none());
    }

    #[test]
    fn ownership_requires_a_positive_match() {
        let event = json!({"session_key":"old"});
        assert!(!owns_process_notification(&event, "new", |_| None));
        assert!(owns_process_notification(&event, "new", |_| Some(
            "new".into()
        )));
        assert!(!owns_process_notification(&event, "", |_| Some("".into())));
    }
}
