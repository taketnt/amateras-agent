//! Silent-process guidance. Promotion arms an existing delivery route only.
use super::process_registry_access::Caller;
use crate::terminal_backends::process_registry::Checkpoint;
use serde_json::{json, Value};
use std::collections::VecDeque;
pub const PROMOTE_AFTER: u32 = 2;
pub const MAX_TRACKED: usize = 512;

#[derive(Debug, Clone, Copy, Default)]
pub struct Delivery {
    pub finite: bool,
    pub hosted: bool,
    pub child: bool,
    pub asynchronous: bool,
    pub route_verified: bool,
    pub finite_reserved: bool,
    pub notifications_enabled: bool,
}
impl Delivery {
    pub fn from_config(cfg: &Value, env_mode: Option<&str>) -> Self {
        let mode = config_inputs::EffectiveConfig(cfg).display_background_process_notifications();
        let off = |v: &str| v.trim().eq_ignore_ascii_case("off");
        Self {
            notifications_enabled: mode != false
                && !mode.as_str().is_some_and(off)
                && !env_mode.is_some_and(off),
            ..Self::default()
        }
    }
    pub fn from_environment(cfg: &Value) -> Self {
        Self::from_config(
            cfg,
            std::env::var("AMATERAS_BACKGROUND_NOTIFICATIONS")
                .ok()
                .as_deref(),
        )
    }
    pub fn finite_turn_delivers_completions(&self) -> bool {
        self.finite && !self.hosted && !self.child && self.notifications_enabled
    }
    pub fn can_deliver(&self, caller: &Caller, row: &Checkpoint) -> bool {
        self.notifications_enabled
            && self.route_verified
            && !self.child
            && caller.sandbox_key == row.owner.sandbox_key
            && (row.owner.session_key.is_empty() || !caller.session_key.is_empty())
            && if self.finite {
                self.finite_turn_delivers_completions()
                    && self.finite_reserved
                    && !caller.task_id.is_empty()
                    && row.owner.task_id == caller.task_id
            } else {
                self.asynchronous
            }
    }
}
#[derive(Default)]
pub struct WaitPolicy {
    disabled: bool,
    tracked: VecDeque<(String, u64, u32)>,
}
impl WaitPolicy {
    pub fn from_config(cfg: &Value) -> Self {
        Self {
            disabled: config_inputs::EffectiveConfig(cfg).terminal_process_wait_auto_notify()
                == false,
            ..Self::default()
        }
    }
    pub fn forget(&mut self, id: &str) {
        self.tracked.retain(|v| v.0 != id);
    }
    fn unchanged(&mut self, id: &str, total: u64) -> u32 {
        if let Some(v) = self.tracked.iter_mut().find(|v| v.0 == id) {
            v.2 = if v.1 == total {
                v.2.saturating_add(1)
            } else {
                0
            };
            v.1 = total;
            return v.2;
        }
        if self.tracked.len() >= MAX_TRACKED {
            self.tracked.pop_front();
        }
        let count = u32::from(total == 0);
        self.tracked.push_back((id.into(), total, count));
        count
    }
    pub fn apply_wait_poll_policy(
        &mut self,
        action: &str,
        row: &Checkpoint,
        output: &mut Value,
        caller: &Caller,
        delivery: Delivery,
    ) -> bool {
        if self.disabled || !output.is_object() {
            return false;
        }
        let id = &row.key.id;
        let running = match action {
            "wait" => output["status"] == "timeout",
            "poll" => output["status"] == "running",
            _ => false,
        };
        if !running || row.exit.is_some() {
            if output["status"] != "interrupted" {
                self.forget(id)
            }
            return false;
        }
        let delivers = delivery.can_deliver(caller, row);
        if action == "wait" && row.notify_on_complete {
            let advice = if delivers {
                " Completion will be delivered on exit."
            } else {
                " Wait again if you need the result."
            };
            output["timeout_note"] = json!(format!(
                "{}{advice}",
                output["timeout_note"].as_str().unwrap_or("")
            ));
        }
        if self.unchanged(id, row.total_output_chars) < PROMOTE_AFTER {
            return false;
        }
        if !delivers {
            if action == "poll" {
                output["note"]=json!(format!("No new output. Use process_manage(action=\"wait\", session_id=\"{id}\", timeout=120) or do other work."));
            }
            return false;
        }
        let note = if delivery.finite {
            "No new output. The finite turn has reserved this completion."
        } else {
            "No new output. Completion will be delivered on exit. Do other work instead of polling."
        };
        if action == "wait" {
            let clamp = output["timeout_note"]
                .as_str()
                .and_then(|s| s.split_once(". Wait window"))
                .map_or("", |v| v.0);
            output["timeout_note"] = json!(if clamp.is_empty() {
                note.to_string()
            } else {
                format!("{clamp}. {note}")
            });
        } else {
            output["note"] = json!(note);
        }
        output["notify_on_complete"] = json!(true);
        !row.notify_on_complete
    }
}

crate::hermes_cli::config::readers! {
    EffectiveConfig {
        terminal_process_wait_auto_notify ["terminal", "process_wait_auto_notify"] => true,
        display_background_process_notifications ["display", "background_process_notifications"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        status,
        timeout_note => "",
    }
}

crate::native::inputs::assign! {
    Result {
        set_note ["note"],
        set_notify_on_complete ["notify_on_complete"] => true,
        set_timeout_note ["timeout_note"],
    }
}

crate::native::inputs::checks! {
    Result {
        status_is_not_interrupted ["status"] ne => "interrupted",
        status_is_running ["status"] eq => "running",
        status_is_timeout ["status"] eq => "timeout",
    }
}
