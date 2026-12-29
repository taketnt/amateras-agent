//! Paint session-scoped state already held by the CLI, without opening the database.
use super::cli_process_notifications::Pending;
use std::collections::VecDeque;

pub const QUEUE_ROWS: usize = 3;
pub type LoopRow = (String, String, String);

pub trait Mirror {
    fn session_id(&self) -> &str;
    fn refresh(&mut self);
}

pub fn sync_automation(
    stale: &mut bool,
    current: &str,
    goal: Option<&mut dyn Mirror>,
    repeat: Option<&mut dyn Mirror>,
) {
    if !std::mem::take(stale) {
        return;
    }
    if let Some(manager) = goal.filter(|m| m.session_id() == current) {
        manager.refresh();
    }
    if let Some(manager) = repeat.filter(|m| m.session_id() == current) {
        manager.refresh();
    }
}

pub fn goal_line(current: &str, goal: Option<(&str, bool, &str)>) -> String {
    goal.filter(|(owner, active, _)| *owner == current && *active)
        .map(|(_, _, text)| text.to_string())
        .unwrap_or_default()
}

pub fn countdown(seconds: f64) -> String {
    let left = seconds.ceil() as u64;
    if left < 60 {
        return format!("{left}s");
    }
    let mins = left.div_ceil(60);
    if mins < 60 {
        format!("{mins}m")
    } else {
        format!("{}h{:02}m", mins / 60, mins % 60)
    }
}

pub struct LoopState<'a> {
    pub session_id: &'a str,
    pub status: &'a str,
    pub prompt: &'a str,
    pub paused_reason: &'a str,
    pub cadence_label: &'a str,
    pub ticks_fired: usize,
    pub times: Option<usize>,
    pub awaiting_response: bool,
    pub next_due_at: f64,
}

pub fn loop_row(current: &str, state: Option<&LoopState<'_>>, now: f64) -> LoopRow {
    let Some(s) =
        state.filter(|s| s.session_id == current && matches!(s.status, "active" | "paused"))
    else {
        return LoopRow::default();
    };
    let n = s.ticks_fired;
    let runs = match s.times {
        Some(total) if total > 0 => format!("{n}/{total} runs"),
        _ if n == 1 => "1 run".into(),
        _ => format!("{n} runs"),
    };
    let prompt = s.prompt.to_string();
    if s.status == "paused" {
        let mut label = "⏸ loop paused".to_string();
        if !s.paused_reason.is_empty() {
            label.push_str(&format!(" · {}", s.paused_reason));
        }
        return (
            "⏸ loop paused".into(),
            format!("{label} · {runs} · {prompt}"),
            prompt,
        );
    }
    let when = if s.awaiting_response {
        "running now".into()
    } else if s.next_due_at > now {
        format!("next in {}", countdown(s.next_due_at - now))
    } else {
        "due, waiting for idle".into()
    };
    (
        format!("↻ loop {when}"),
        format!("↻ loop · {} · {runs} · {when} · {prompt}", s.cadence_label),
        prompt,
    )
}

pub fn queued_prompts(
    current: &str,
    published: &[Pending],
    local: &VecDeque<Pending>,
    consumed: impl Fn(&str) -> bool,
) -> Vec<String> {
    let owned = if current.is_empty() {
        &[][..]
    } else {
        published
    };
    owned
        .iter()
        .chain(local)
        .filter_map(|item| {
            let text = match item {
                Pending::Voice(s) | Pending::Text(s) | Pending::Seeded { text: s, .. } => s.clone(),
                Pending::Timeline(v) if v.display_text.is_empty() => v.text.clone(),
                Pending::Timeline(v) => v.display_text.clone(),
                Pending::Batch(batch) => batch.display_text(&consumed),
                Pending::GoalReminder => return None,
            };
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            (!line.is_empty()).then_some(line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_up_and_preserves_gateway_fifo() {
        assert_eq!(countdown(-1.0), "0s");
        assert_eq!(countdown(59.1), "1m");
        assert_eq!(countdown(60.01), "2m");
        assert_eq!(countdown(3599.0), "1h00m");
        assert_eq!(countdown(3601.0), "1h01m");
        let local = VecDeque::from([Pending::Voice("a  b".into())]);
        let owned = [Pending::Text("gateway\nfirst".into())];
        assert_eq!(
            queued_prompts("id", &owned, &local, |_| false),
            ["gateway first", "a b"]
        );
        assert_eq!(queued_prompts("", &owned, &local, |_| false), ["a b"]);
        assert_eq!(goal_line("id", Some(("other", true, "goal"))), "");
    }
}
