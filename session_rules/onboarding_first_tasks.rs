//! First-task metadata and selection. This module never loads skills or contacts services.
use super::onboarding_flow::Facts;
use serde_json::{json, Value};
use std::collections::HashSet;

pub const FIXED_ID: &str = "amateras";
pub const OWN_ID: &str = "own";
pub const MAX_PICKS: usize = 4;
pub const MAX_LABEL: usize = 32;

#[derive(Clone, Copy)]
enum Requirement {
    Always,
    Plugin(&'static str),
    Connected,
    Mac,
}
pub struct FirstTask {
    pub id: &'static str,
    pub label: &'static str,
    requirement: Requirement,
    pub skills: &'static [&'static str],
}

const fn task(
    id: &'static str,
    label: &'static str,
    requirement: Requirement,
    skills: &'static [&'static str],
) -> FirstTask {
    FirstTask {
        id,
        label,
        requirement,
        skills,
    }
}
use Requirement::{Always, Connected, Mac, Plugin};
pub const FIRST_TASKS: &[FirstTask] = &[
    task(
        "games",
        "Tune my games for this PC",
        Plugin("nvidia-app"),
        &["nvidia-app:nvidia-app"],
    ),
    task(
        "broadcast",
        "Make my mic and camera pro",
        Plugin("nvidia-broadcast"),
        &["nvidia-broadcast:nvidia-broadcast"],
    ),
    task(
        "blender",
        "Build a 3D scene in Blender",
        Plugin("blender"),
        &["blender:blender"],
    ),
    task("brief", "Brief me on today", Connected, &["claude-design"]),
    task(
        "week",
        "Recap my week on one page",
        Connected,
        &["weekly-review-planning", "claude-design"],
    ),
    task(
        "mac",
        "Set up my Mac helpers",
        Mac,
        &["apple-reminders", "apple-notes", "amateras-agent"],
    ),
    task("notes", "Turn my notes into a wiki", Always, &["obsidian"]),
    task(
        "explain",
        "Explain a topic I care about",
        Always,
        &[
            "grounded-citations",
            "claude-design",
            "p5js",
            "blocked-page-recovery",
        ],
    ),
    task(
        "youtube",
        "Turn a video into a page",
        Always,
        &["youtube-content", "claude-design", "p5js"],
    ),
    task(
        "watch",
        "Watch something for me daily",
        Always,
        &[
            "competitor-news-monitor|product-price-monitor",
            "grounded-citations",
        ],
    ),
    task(
        "site",
        "Design a page for me",
        Always,
        &["claude-design", "popular-web-designs", "p5js"],
    ),
    task(
        "repo",
        "Map one of my repos",
        Always,
        &["codebase-inspection", "architecture-diagram", "github"],
    ),
];

pub fn eligible_tasks(facts: &Facts, picks: &Value) -> Vec<&'static FirstTask> {
    FIRST_TASKS
        .iter()
        .filter(|t| match t.requirement {
            Always => true,
            Mac => facts.os == "macos",
            Connected => picks["connected"].as_array().is_some_and(|v| !v.is_empty()),
            Plugin(name) => picks["installed"]
                .as_array()
                .is_some_and(|v| v.iter().any(|p| p == name)),
        })
        .collect()
}
pub fn card_options(chosen: &Value) -> Vec<Value> {
    let mut out = chosen.as_array().cloned().unwrap_or_default();
    out.push(json!({"id":FIXED_ID,"label":"Explain how Amateras works"}));
    out
}
pub fn pick_error(options: &Value, facts: &Facts, picks: &Value) -> Option<String> {
    let eligible: Vec<_> = eligible_tasks(facts, picks)
        .into_iter()
        .map(|t| t.id)
        .collect();
    let mut issues = vec![];
    let mut seen = HashSet::new();
    match options.as_array() {
        Some(rows) if rows.len() > MAX_PICKS => issues.push(format!("pick at most {MAX_PICKS}")),
        Some(rows) if !rows.is_empty() => {
            for row in rows {
                let Some(id) = row["id"].as_str() else {
                    issues.push("each option requires id and label".into());
                    continue;
                };
                let label = row["label"].as_str().unwrap_or_default();
                if id == FIXED_ID {
                    issues.push(format!("{id} is added automatically"))
                } else if !eligible.contains(&id) {
                    issues.push(format!("{id} is not eligible"))
                } else if seen.contains(id) {
                    issues.push(format!("{id} is picked twice"))
                } else if label.trim().is_empty() {
                    issues.push(format!("the label for {id} is empty"))
                } else if label.chars().count() > MAX_LABEL {
                    issues.push(format!("the label for {id} exceeds {MAX_LABEL} characters"))
                } else {
                    seen.insert(id);
                }
            }
        }
        _ => issues.push("options is required".into()),
    }
    (!issues.is_empty()).then(|| {
        format!(
            "{}. Pick up to {MAX_PICKS} of these ids: {}.",
            issues.join("; "),
            eligible.join(", ")
        )
    })
}
/// Resolve local registry names, preserving alternatives and dropping unavailable skills.
pub fn task_skills(option: &str, mut resolve: impl FnMut(&str) -> Option<String>) -> Vec<String> {
    let names: &[&str] = if option == FIXED_ID {
        &["amateras-agent", "claude-design", "p5js"]
    } else {
        FIRST_TASKS
            .iter()
            .find(|t| t.id == option)
            .map_or(&["amateras-agent"][..], |t| t.skills)
    };
    names
        .iter()
        .copied()
        .chain(["humanizer"])
        .filter_map(|entry| {
            let names: Vec<_> = entry
                .split('|')
                .filter_map(&mut resolve)
                .filter(|s| !s.is_empty())
                .collect();
            (!names.is_empty()).then(|| names.join(" or "))
        })
        .collect()
}

crate::native::inputs::required! {
    Option {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Option {
        id,
        label,
    }
    Picks {
        connected,
        installed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eligibility_uses_observed_capabilities() {
        let facts = Facts::new("macos");
        let picks = json!({"connected":["mail"],"installed":["blender"]});
        let ids: Vec<_> = eligible_tasks(&facts, &picks)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(&ids[..4], &["blender", "brief", "week", "mac"]);
        assert!(!ids.contains(&FIXED_ID));
        assert!(pick_error(
            &json!([{"id":"mac","label":"あ".repeat(32)}]),
            &facts,
            &picks
        )
        .is_none());
        let e=pick_error(&json!([{"id":"notes","label":"ok"},{"id":"notes","label":"again"},{"id":"games","label":"a"},{"id":"repo","label":"あ".repeat(33)}]),&facts,&picks).unwrap();
        assert!(e.contains("twice") && e.contains("games") && e.contains("32"));
        assert!(pick_error(&json!([{"id":FIXED_ID,"label":"x"}]), &facts, &picks).is_some());
        assert!(pick_error(&json!([]), &facts, &picks).is_some());
    }
    #[test]
    fn skill_lookup_drops_uninstalled_names() {
        assert_eq!(
            task_skills("watch", |s| (s != "grounded-citations")
                .then(|| s.to_owned())),
            [
                "competitor-news-monitor or product-price-monitor",
                "humanizer"
            ]
        );
        assert!(task_skills("own", |_| None).is_empty());
    }
}
