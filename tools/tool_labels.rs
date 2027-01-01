use super::mcp::schema::MCP_TOOL_NAME_PREFIX;
use super::tool_search_catalog::Scope;
use serde_json::{json, Value};
pub const BRIDGE_TOOL_NAMES: [&str; 3] = ["tool_call", "tool_search", "tool_describe"];
pub const CONNECTOR_EMOJI: &str = "🔗";
pub const MCP_EMOJI: &str = "🔌";
pub const SEARCH_EMOJI: &str = "🔎";
pub const DESCRIBE_EMOJI: &str = "📖";
pub const DEFAULT_TOOL_EMOJI: &str = "⚡";
pub struct ToolLabel {
    pub kind: &'static str,
    pub app: String,
    pub action: String,
    pub emoji: String,
    pub name: String,
    pub preview: String,
}
impl ToolLabel {
    pub fn text(&self) -> String {
        if self.action.is_empty() {
            self.app.clone()
        } else {
            format!("{} · {}", self.app, self.action)
        }
    }
    pub fn as_payload(&self) -> Value {
        json!({"kind":self.kind,"app":self.app,"action":self.action,"emoji":self.emoji,"name":self.name,"preview":self.preview,"text":self.text()})
    }
}
pub fn app_title(slug: &str) -> String {
    let key = slug.trim();
    match key.to_ascii_lowercase().as_str() {
        "discord" => "Discord",
        "figma" => "Figma",
        "github" => "GitHub",
        "gmail" => "Gmail",
        "googlecalendar" => "Google Calendar",
        "googledocs" => "Google Docs",
        "googledrive" => "Google Drive",
        "jira" => "Jira",
        "linear" => "Linear",
        "notion" => "Notion",
        "outlook" => "Outlook",
        "slack" => "Slack",
        "stripe_mcp" => "Stripe",
        "todoist" => "Todoist",
        _ => {
            let name = key
                .replace(['-', '_'], " ")
                .split_whitespace()
                .map(|word| {
                    let mut chars = word.chars();
                    format!("{}{}", chars.next().unwrap().to_uppercase(), chars.as_str())
                })
                .collect::<Vec<_>>()
                .join(" ");
            return if name.is_empty() { key.into() } else { name };
        }
    }
    .into()
}
fn action(tool: &str, app: &str) -> String {
    let prefix = format!("{}_", app.replace('-', "_"));
    let tool = if !app.is_empty()
        && tool
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(&prefix))
    {
        &tool[prefix.len()..]
    } else {
        tool
    };
    tool.replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
pub fn label_for_tool_name(scope: &Scope<'_>, name: &str, args: &Value) -> Option<ToolLabel> {
    let (entry, _) = scope.lookup(name)?;
    let mut out = ToolLabel {
        kind: "tool",
        app: app_title(name),
        action: String::new(),
        emoji: if entry.emoji.is_empty() {
            DEFAULT_TOOL_EMOJI.into()
        } else {
            entry.emoji.clone()
        },
        name: name.into(),
        preview: String::new(),
    };
    if let Some((slug, tool)) = name
        .strip_prefix("connectors__")
        .and_then(|s| s.split_once("__"))
    {
        out.kind = "connector";
        out.app = app_title(slug);
        out.action = action(tool, slug);
        out.emoji = CONNECTOR_EMOJI.into();
        if let Some(alias) = args["connector_alias"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(safe) = (scope.preview)(alias) {
                out.action.push_str(&format!(" ({safe})"))
            }
        }
    } else if let Some((slug, tool)) = name
        .strip_prefix(MCP_TOOL_NAME_PREFIX)
        .and_then(|s| s.split_once("__"))
        .filter(|(_, tool)| !tool.is_empty())
    {
        out.kind = "mcp";
        out.app = app_title(slug);
        out.action = action(tool, "");
        out.emoji = MCP_EMOJI.into();
    }
    Some(out)
}
pub fn labels_for_call(scope: &Scope<'_>, name: &str, args: &Value) -> Vec<ToolLabel> {
    if matches!(name, "tool_search" | "tool_describe") {
        if !scope.bridge_allowed(name) {
            return vec![];
        }
        let (app, phrase, emoji) = if name == "tool_search" {
            let first = args["queries"].as_str().or_else(|| {
                args["queries"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|s| !s.trim().is_empty())
            });
            (
                "Searching tools",
                first.and_then(scope.preview).unwrap_or_default(),
                SEARCH_EMOJI,
            )
        } else {
            let count = args["names"].as_array().map_or_else(
                || {
                    usize::from(
                        args["names"]
                            .as_str()
                            .is_some_and(|s| scope.lookup(s).is_some()),
                    )
                },
                |names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|n| scope.lookup(n).is_some())
                        .count()
                },
            );
            (
                "Reading tool details",
                format!("{count} tool{}", if count == 1 { "" } else { "s" }),
                DESCRIBE_EMOJI,
            )
        };
        return vec![ToolLabel {
            kind: "tool",
            app: app.into(),
            action: phrase,
            emoji: emoji.into(),
            name: name.into(),
            preview: String::new(),
        }];
    }
    if name != "tool_call" {
        return label_for_tool_name(scope, name, args)
            .filter(|l| l.kind != "tool")
            .into_iter()
            .collect();
    }
    if !scope.bridge_allowed(name) {
        return vec![];
    }
    let Ok(entries) = crate::session_rules::tool_call_entries::normalize_tool_call_entries(args)
    else {
        return vec![];
    };
    entries
        .iter()
        .filter_map(|e| label_for_tool_name(scope, &e.name, &e.arguments))
        .collect()
}
#[test]
fn names() {
    assert_eq!(app_title("googlecalendar"), "Google Calendar");
    assert_eq!(action("MY_TOOL_FETCH_DATA", "my-tool"), "fetch data");
}

crate::native::inputs::fields! {
    Args {
        calls,
        names,
        queries,
    }
    Arguments {
        connector_alias,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        arguments,
        name,
    }
}
