use crate::cron::{
    suggestion_catalog::seed_catalog_suggestions,
    suggestions::{AcceptError, SuggestionStore},
};
use serde_json::Value;

pub fn format_pending(rows: &[Value]) -> String {
    if rows.is_empty() {
        return "No suggested automations. Try /suggestions catalog.".into();
    }
    let mut lines = vec![String::from(
        "Suggested automations — /suggestions accept N or dismiss N:",
    )];
    for (i, row) in rows.iter().enumerate() {
        let title = row["title"].as_str().unwrap_or("(untitled)");
        let schedule = row["job_spec"]["schedule"].as_str().unwrap_or("?");
        let source = row["source"].as_str().unwrap_or("?");
        lines.push(format!("  {}. {title}  [{schedule}]  ({source})", i + 1));
        if let Some(desc) = row["description"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            lines.push(format!("     {desc}"));
        }
    }
    lines.join("\n")
}

pub fn handle_suggestions_command(
    store: &SuggestionStore,
    args: &str,
    origin: Option<&Value>,
    surface: &str,
    create: impl FnOnce(Value) -> Result<Value, AcceptError>,
) -> Result<String, AcceptError> {
    let mut words = args.split_whitespace();
    let cmd = words.next().unwrap_or_default().to_ascii_lowercase();
    let key = words.collect::<Vec<_>>().join(" ");
    let missing = || format!("No pending suggestion matches '{key}'.");
    Ok(match cmd.as_str() {
        "" => format_pending(&store.list_pending()),
        "accept" | "add" | "schedule" => {
            if key.is_empty() {
                return Ok("Usage: /suggestions accept <number|id>".into());
            }
            let Some(job) = store.accept_suggestion(&key, origin, create)? else {
                return Ok(missing());
            };
            let name = job["name"].as_str().unwrap_or("automation");
            let schedule = job["schedule_display"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| job["job_spec"]["schedule"].as_str())
                .filter(|s| !s.is_empty())
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            let hint = if surface == "cli" {
                "Manage it with /cron."
            } else {
                "Ask to list, pause, or remove it."
            };
            format!("Scheduled '{name}'{schedule}. {hint}")
        }
        "dismiss" | "no" | "reject" => {
            if key.is_empty() {
                "Usage: /suggestions dismiss <number|id>".into()
            } else if store.dismiss_suggestion(&key)? {
                "Dismissed.".into()
            } else {
                missing()
            }
        }
        "clear" => format!(
            "Cleared {} resolved suggestion record(s).",
            store.clear_resolved()?
        ),
        "catalog" => {
            let added = seed_catalog_suggestions(store, &[])?;
            let titles = added
                .iter()
                .map(|r| r["title"].as_str().unwrap_or("?"))
                .collect::<Vec<_>>();
            format!(
                "Added {} suggestion(s): {}. Run /suggestions to review.",
                titles.len(),
                titles.join(", ")
            )
        }
        _ => "Usage: /suggestions [accept N|dismiss N|catalog|clear]".into(),
    })
}

#[test]
fn pending_list_shows_numbers_and_schedule() {
    let rendered =
        format_pending(&[serde_json::json!({"title":"Daily","job_spec":{"schedule":"8am"}})]);
    assert!(rendered.contains("1. Daily  [8am]"));
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        job_spec => {},
        name => "automation",
        schedule_display,
    }
}
