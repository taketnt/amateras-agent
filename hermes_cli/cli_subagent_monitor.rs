//! Session-local monitor state. No polling threads or process permissions are created here.
use super::{
    cli_process_dock as procs,
    cli_session_dock::{self, LoopState},
};
use serde_json::{json, Value};

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Snapshot {
    pub agents: Vec<Value>,
    pub processes: Vec<Value>,
    pub goal: String,
    pub repeat: cli_session_dock::LoopRow,
    pub queued: Vec<String>,
}

#[derive(Default)]
pub struct SubagentMonitor {
    pub view: Snapshot,
    selected: Option<(bool, String)>,
    polled: Option<f64>,
    pub collapsed: bool,
    pub detail: bool,
}

pub fn modal_prompt_active(state: &Value) -> bool {
    [
        "_clarify_state",
        "_approval_state",
        "_slash_confirm_state",
        "_sudo_state",
        "_secret_state",
        "_connection_state",
        "_model_picker_state",
        "_command_palette_state",
    ]
    .iter()
    .any(|key| {
        let v = &state[*key];
        !v.is_null() && v != false && v != ""
    })
}

fn clip(s: &str, columns: usize) -> String {
    let mut text: String = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(columns.saturating_add(1))
        .collect();
    if text.chars().count() > columns {
        text = text.chars().take(columns.saturating_sub(1)).collect();
        if columns > 0 {
            text.push('…');
        }
    }
    text
}

pub trait Control {
    fn stop_process(&mut self, id: &str) -> Result<(), String>;
    fn subagent(&mut self, id: &str, action: &str, message: Option<&str>) -> Result<(), String>;
}

impl SubagentMonitor {
    pub fn poll_due(&mut self, now: f64) -> bool {
        if !now.is_finite() || self.polled.is_some_and(|t| now >= t && now - t < 1.0) {
            return false;
        }
        self.polled = Some(now);
        true
    }

    pub fn poll_soon(&mut self) {
        self.polled = None;
    }

    pub fn roster(&self) -> impl Iterator<Item = (bool, &Value)> {
        self.view
            .agents
            .iter()
            .map(|r| (false, r))
            .chain(self.view.processes.iter().map(|r| (true, r)))
    }

    pub fn selected(&self) -> Option<&Value> {
        let (process, key) = self.selected.as_ref()?;
        self.roster()
            .find(|(p, r)| p == process && r["key"] == key.as_str())
            .map(|(_, r)| r)
    }

    pub fn refresh(&mut self, mut snapshot: Snapshot, now: f64) -> bool {
        snapshot.agents.retain_mut(|r| {
            let Some(id) = r["subagent_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
            else {
                return false;
            };
            let started = r["started_at"]
                .as_f64()
                .filter(|n| *n != 0.0)
                .unwrap_or(now);
            r["elapsed"] = json!((now - started).max(0.0) as u64);
            r["key"] = json!(id);
            if !r["last_tool"].is_string() {
                r["last_tool"] = json!("");
            }
            if let Some(m) = r.as_object_mut() {
                m.remove("running_seconds");
            }
            true
        });
        snapshot
            .processes
            .retain(|r| r["kind"] == "process" && r["key"].as_str().is_some_and(|s| !s.is_empty()));
        let changed = snapshot != self.view;
        self.view = snapshot;
        if self.selected().is_none() {
            self.selected = None;
            self.select(0);
        }
        changed
    }

    pub fn select(&mut self, delta: isize) {
        let keys: Vec<_> = self
            .roster()
            .filter_map(|(p, r)| Some((p, r["key"].as_str()?.to_owned())))
            .collect();
        if keys.is_empty() {
            self.selected = None;
            return;
        }
        let index = keys
            .iter()
            .position(|k| Some(k) == self.selected.as_ref())
            .unwrap_or(0);
        let n = keys.len() as isize;
        self.selected =
            Some(keys[(index as isize + delta.rem_euclid(n)).rem_euclid(n) as usize].clone());
    }

    pub fn control(
        &self,
        host: &mut impl Control,
        action: &str,
        message: Option<&str>,
        modal: &Value,
    ) -> Result<(), String> {
        if modal_prompt_active(modal) {
            return Err("a prompt owns the input".into());
        }
        let (process, id) = self.selected.as_ref().ok_or("no selection")?;
        let row = self.selected().ok_or("selection expired")?;
        if *process {
            if action != "stop" || row["status"] != "running" {
                return Err("cannot steer a process".into());
            }
            host.stop_process(id)
        } else if action == "stop"
            || action == "steer" && message.is_some_and(|m| !m.trim().is_empty())
        {
            host.subagent(id, action, message)
        } else {
            Err("invalid agent action".into())
        }
    }

    pub fn dock_text(&self, columns: usize, rows: usize) -> String {
        if columns == 0 || rows == 0 {
            return String::new();
        }
        let mut lines = Vec::new();
        for (process, row) in self.roster() {
            let activity = if process {
                procs::process_activity(row)
            } else if let Some(tool) = row["last_tool"].as_str().filter(|s| !s.is_empty()) {
                format!("last: {tool}")
            } else {
                row["status"].as_str().unwrap_or("starting").to_owned()
            };
            let name = if process {
                row["command"].as_str()
            } else {
                row["task"].as_str()
            };
            lines.push(format!(
                "{} · {activity}",
                name.or_else(|| row["key"].as_str()).unwrap_or("-")
            ));
        }
        for text in [&self.view.goal, &self.view.repeat.1]
            .into_iter()
            .chain(&self.view.queued)
        {
            if !text.is_empty() {
                lines.push(text.clone());
            }
        }
        if self.collapsed && !lines.is_empty() {
            return clip(
                &format!(
                    "{} live · {} processes · {} queued · {}",
                    self.view.agents.len(),
                    self.view.processes.len(),
                    self.view.queued.len(),
                    lines[0]
                ),
                columns,
            );
        }
        lines
            .iter()
            .take(rows)
            .map(|s| clip(s, columns))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Snapshot {
    pub fn automation(
        &mut self,
        session: &str,
        goal: Option<(&str, bool, &str)>,
        repeat: Option<&LoopState<'_>>,
        now: f64,
    ) {
        self.goal = cli_session_dock::goal_line(session, goal);
        self.repeat = cli_session_dock::loop_row(session, repeat, now);
    }
}

#[test]
fn process_and_agent_ids_do_not_collide() {
    let mut m = SubagentMonitor::default();
    let view = Snapshot {
        agents: vec![json!({"subagent_id":"same","started_at":10})],
        processes: vec![json!({"key":"same","kind":"process","status":"running"})],
        ..Snapshot::default()
    };
    assert!(m.refresh(view.clone(), 12.0));
    assert_eq!(m.selected().unwrap()["elapsed"], 2);
    m.select(-1);
    assert!(!m.refresh(view, 12.0));
    assert_eq!(m.selected().unwrap()["kind"], "process");
    assert!(modal_prompt_active(&json!({"_secret_state":{"open":true}})));
    assert!(m.poll_due(2.0) && !m.poll_due(2.1));
}
