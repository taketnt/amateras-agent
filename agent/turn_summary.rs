use serde_json::Value;

type VerbCounts = Vec<(&'static str, &'static str, usize)>;
pub const SUMMARY_PREFIX: &str = "⋯";
#[derive(Default, Clone, Debug)]
pub struct TurnTally {
    verbs: Vec<(&'static str, VerbCounts)>,
    pub other_tools: usize,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub has_line_deltas: bool,
}
impl TurnTally {
    pub fn total_tools(&self) -> usize {
        self.other_tools
            + self
                .verbs
                .iter()
                .flat_map(|v| v.1.iter())
                .map(|n| n.2)
                .sum::<usize>()
    }
}
#[derive(Default)]
pub struct TurnSummaryCollector {
    pub tally: TurnTally,
}
impl TurnSummaryCollector {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn begin(&mut self) {
        self.tally = TurnTally::default();
    }
    pub fn record_tool(&mut self, name: &str, result: &Value, is_error: bool) {
        if name.is_empty() || name.starts_with('_') || is_error {
            return;
        }
        let t = &mut self.tally;
        let (verb, singular, plural) = match name {
            "write_file" => ("edited", "file", "files"),
            "patch" => ("edited", "file", "files"),
            "read_file" => ("read", "file", "files"),
            "web_extract" => ("read", "page", "pages"),
            "terminal" => ("ran", "command", "commands"),
            "execute_code" => ("ran", "script", "scripts"),
            "search_files" => ("searched", "path", "paths"),
            "web_search" => ("searched the web", "time", "times"),
            "session_search" => ("searched sessions", "time", "times"),
            "browser_navigate" => ("browsed", "page", "pages"),
            "skill_view" => ("read", "skill", "skills"),
            "skill_manage" => ("updated", "skill", "skills"),
            "skills_list" => ("listed skills", "time", "times"),
            "todo_list" => ("updated", "task list", "task lists"),
            "delegate_task" => ("delegated", "task", "tasks"),
            "memory" => ("updated", "memory", "memories"),
            _ => {
                t.other_tools += 1;
                return;
            }
        };
        let index = t.verbs.iter().position(|v| v.0 == verb).unwrap_or_else(|| {
            t.verbs.push((verb, Vec::new()));
            t.verbs.len() - 1
        });
        let nouns = &mut t.verbs[index].1;
        if let Some(entry) = nouns.iter_mut().find(|n| n.1 == plural) {
            entry.2 += 1;
        } else {
            nouns.push((singular, plural, 1));
        }
        if name != "patch" {
            return;
        }
        let parsed = result
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        if let Some(diff) = parsed.as_ref().unwrap_or(result)["diff"].as_str() {
            for line in diff.lines() {
                if line.starts_with("+++") || line.starts_with("---") {
                    continue;
                }
                if line.starts_with('+') {
                    t.lines_added += 1;
                }
                if line.starts_with('-') {
                    t.lines_removed += 1;
                }
            }
            t.has_line_deltas = t.lines_added + t.lines_removed > 0;
        }
    }
    pub fn render(&self, seconds: f64) -> String {
        format_turn_summary(seconds, &self.tally, 4)
    }
}
pub fn format_elapsed(seconds: f64) -> String {
    let s = seconds.max(0.);
    if s < 60. {
        return format!("{s:.1}s");
    }
    let n = s.round_ties_even() as u64;
    format!("{}m{:02}s", n / 60, n % 60)
}
pub fn format_turn_summary(seconds: f64, t: &TurnTally, max_segments: usize) -> String {
    if t.total_tools() == 0 && seconds < 2. {
        return String::new();
    }
    let mut groups = t.verbs.iter().collect::<Vec<_>>();
    groups.sort_by_key(|v| match v.0 {
        "edited" => 0,
        "read" => 1,
        "ran" => 2,
        _ => 3,
    });
    let mut parts = Vec::new();
    for (verb, nouns) in groups {
        let values = nouns
            .iter()
            .map(|&(one, many, n)| format!("{n} {}", if n == 1 { one } else { many }))
            .collect::<Vec<_>>();
        let mut part = format!("{verb} {}", values.join(", "));
        if *verb == "edited" && t.has_line_deltas {
            part.push_str(&format!(" +{} -{}", t.lines_added, t.lines_removed));
        }
        parts.push(part);
    }
    if t.other_tools > 0 {
        parts.push(format!(
            "called {} tool{}",
            t.other_tools,
            if t.other_tools == 1 { "" } else { "s" }
        ));
    }
    if max_segments > 0 && parts.len() > max_segments {
        let extra = parts.len() - max_segments;
        parts.truncate(max_segments);
        parts.push(format!("+{extra} more"));
    }
    parts.insert(0, format_elapsed(seconds));
    format!("{SUMMARY_PREFIX} {}", parts.join(" · "))
}
pub fn format_token_flow(count: i64, arrow: &str) -> String {
    match count {
        ..=0 => String::new(),
        1..=999 => format!("{arrow} {count} tok"),
        1000..=999999 => format!("{arrow} {:.1}k tok", count as f64 / 1000.),
        _ => format!("{arrow} {:.1}M tok", count as f64 / 1_000_000.),
    }
}

crate::native::inputs::fields! {
    Payload {
        diff,
    }
}

pub const MIN_TOOLLESS_SECONDS: f64 = 2.0;
pub const MAX_SEGMENTS: usize = 4;
