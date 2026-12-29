//! Catalog entries remain inert until explicitly seeded and accepted.
use super::suggestions::{Suggestion, SuggestionStore};
use serde_json::Value;
use std::{io, sync::LazyLock};

pub type CatalogEntry = Value;
pub static CATALOG: LazyLock<Vec<CatalogEntry>> = LazyLock::new(|| {
    serde_json::from_str(r###"
[
  {
    "key": "catalog:daily-briefing",
    "title": "Daily briefing",
    "description": "Every morning at 8am, a short briefing: today's calendar, weather, and anything urgent waiting on you.",
    "job_spec": {
      "prompt": "Produce a concise morning briefing for the user: today's calendar events, the local weather, and any urgent items (unread important email, due tasks). Keep it short and scannable. If you have no connected data sources, give a brief general good-morning with the date and offer to connect calendar/email.",
      "schedule": "0 8 * * *",
      "name": "Daily briefing",
      "deliver": "origin"
    }
  },
  {
    "key": "catalog:important-mail-monitor",
    "title": "Important-mail monitor",
    "description": "Check your inbox periodically and ping you ONLY about mail that actually needs attention — never the newsletters.",
    "job_spec": {
      "prompt": "Review new mail using only the user's connected mail source. Report messages that require a reply today, come from a manager or relative, or mention a deadline. Return [SILENT] if none qualify. If no source is connected, explain this and stop.",
      "schedule": "every 30m",
      "name": "Important-mail monitor",
      "deliver": "origin"
    }
  },
  {
    "key": "catalog:weekly-review",
    "title": "Weekly review",
    "description": "Every Sunday evening, a recap of the week: what got done, what's still open, and what's coming up next week.",
    "job_spec": {
      "prompt": "Produce a weekly review for the user: summarize what was accomplished this week, list still-open items, and preview next week's calendar. Pull from whatever sources are connected (calendar, task tools, recent conversations). Keep it tight.",
      "schedule": "0 18 * * 0",
      "name": "Weekly review",
      "deliver": "origin"
    }
  },
  {
    "key": "catalog:standup-reminder",
    "title": "Workday start reminder",
    "description": "A weekday nudge at 9am with your day's agenda and top priorities, so you start focused.",
    "job_spec": {
      "prompt": "Give the user a brief weekday start-of-day nudge: their calendar for today and the 1-3 highest-priority things to focus on, inferred from recent context and any task tools. Encouraging, short, one message.",
      "schedule": "0 9 * * 1-5",
      "name": "Workday start reminder",
      "deliver": "origin"
    }
  }
]
"###).expect("valid built-in suggestion catalog")
});

pub fn seed_catalog_suggestions(
    store: &SuggestionStore,
    keys: &[String],
) -> io::Result<Vec<Value>> {
    let mut created = Vec::new();
    for entry in CATALOG.iter() {
        let key = entry["key"].as_str().expect("catalog key");
        if !keys.is_empty() && !keys.iter().any(|k| k == key) {
            continue;
        }
        if let Some(record) = store.add_suggestion(Suggestion {
            title: entry["title"].as_str().expect("catalog title"),
            description: entry["description"].as_str().expect("catalog description"),
            source: "catalog",
            job_spec: entry["job_spec"].clone(),
            dedup_key: key,
            requested: true,
        })? {
            created.push(record)
        }
    }
    Ok(created)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_has_four_local_inert_templates() {
        assert_eq!(CATALOG.len(), 4);
        for entry in CATALOG.iter() {
            assert_eq!(entry["job_spec"]["deliver"], "origin");
            assert!(entry["job_spec"].get("script").is_none());
        }
    }
}
