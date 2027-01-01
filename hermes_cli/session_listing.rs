//! Profile-scoped browsing and search shared by CLI and gateway clients.
use crate::{
    persistence::conversation::sessions::{
        SessionOrder, SessionQuery, SessionRepository, SessionWindow,
    },
    utils::booleans::parse_bool,
};
use serde_json::{json, Value};
use std::path::Path;

pub const SUBAGENT_SOURCE: &str = "subagent";
pub fn show_subagent_sessions(home: &Path, read: impl FnOnce(&Path) -> Option<Value>) -> bool {
    read(home).is_some_and(|cfg| parse_bool(&cfg["sessions"]["show_subagents"], false))
}
pub fn subagent_listing_scope(
    source: Option<&str>,
    sources: Option<&[String]>,
    exclude: Option<&[String]>,
    show: impl FnOnce() -> bool,
) -> (bool, Option<Vec<String>>) {
    let excluded = exclude.unwrap_or_default();
    if source.is_some_and(|s| !s.is_empty())
        || sources.is_some_and(|s| !s.is_empty())
        || !excluded.is_empty() && !excluded.iter().any(|s| s == SUBAGENT_SOURCE)
        || !show()
    {
        return (false, exclude.map(|e| e.to_vec()));
    }
    let rest: Vec<_> = excluded
        .iter()
        .filter(|s| s.as_str() != SUBAGENT_SOURCE)
        .cloned()
        .collect();
    (true, (!rest.is_empty()).then_some(rest))
}
pub fn parse_session_listing_parts(parts: &[&str]) -> (bool, bool, String, Option<String>) {
    let (mut all, mut full) = (false, false);
    for (i, part) in parts.iter().enumerate() {
        match part
            .trim_matches(super::input_sanitize::whitespace)
            .to_lowercase()
            .as_str()
        {
            "list" | "ls" | "browse" => {}
            "all" | "--all" => all = true,
            "full" | "--full" => full = true,
            "search" | "find" => {
                return (
                    all,
                    full,
                    String::new(),
                    Some(
                        parts[i + 1..]
                            .join(" ")
                            .trim_matches(super::input_sanitize::whitespace)
                            .to_owned(),
                    ),
                )
            }
            _ => {
                return (
                    all,
                    full,
                    parts[i..]
                        .join(" ")
                        .trim_matches(super::input_sanitize::whitespace)
                        .into(),
                    None,
                )
            }
        }
    }
    (all, full, String::new(), None)
}
pub struct Listing<'a> {
    pub source: Option<&'a str>,
    pub session_key: Option<&'a str>,
    pub current_session_id: Option<&'a str>,
    pub include_current_session: bool,
    pub include_all_sources: bool,
    pub include_unnamed: bool,
    pub search_query: Option<&'a str>,
    pub limit: usize,
    pub exclude_sources: Vec<String>,
    pub order_by_last_active: bool,
}
impl Default for Listing<'_> {
    fn default() -> Self {
        Self {
            source: None,
            session_key: None,
            current_session_id: None,
            include_current_session: false,
            include_all_sources: false,
            include_unnamed: false,
            search_query: None,
            limit: 10,
            exclude_sources: vec![],
            order_by_last_active: false,
        }
    }
}
impl Listing<'_> {
    fn search(&self) -> Option<&str> {
        self.search_query
            .map(|s| s.trim_matches(super::input_sanitize::whitespace))
            .filter(|s| !s.is_empty())
    }
    pub fn query(&self) -> (SessionQuery, SessionWindow) {
        let query = SessionQuery {
            sources: self
                .source
                .filter(|s| !self.include_all_sources && !s.is_empty())
                .map(|s| vec![s.into()]),
            session_key: self.session_key.map(str::to_owned),
            exclude_sources: self.exclude_sources.clone(),
            search_text: self.search().map(str::to_owned),
            order: if self.search().is_some() || self.order_by_last_active {
                SessionOrder::LastActive
            } else {
                SessionOrder::StartedAt
            },
            ..Default::default()
        };
        (
            query,
            SessionWindow {
                limit: Some(i64::try_from(self.limit.saturating_mul(4)).unwrap_or(i64::MAX)),
                offset: 0,
            },
        )
    }
    pub fn select(&self, rows: impl IntoIterator<Item = Value>) -> Vec<Value> {
        rows.into_iter()
            .filter_map(|mut row| {
                let current = self
                    .current_session_id
                    .is_some_and(|s| !s.is_empty() && row["id"] == s);
                if current {
                    if !self.include_current_session {
                        return None;
                    }
                    row["is_current_session"] = json!(true);
                } else if !self.include_unnamed
                    && self.search().is_none()
                    && row["title"].as_str().is_none_or(str::is_empty)
                {
                    return None;
                }
                Some(row)
            })
            .take(self.limit)
            .collect()
    }
}
pub fn query_session_listing<R: SessionRepository>(
    db: &R,
    options: &Listing<'_>,
) -> Result<Vec<Value>, R::Error> {
    let (query, window) = options.query();
    let entries = db.list_sessions(query, window, false, true)?;
    Ok(options.select(entries.iter().map(|e| e.as_list_row())))
}
pub fn format_gateway_session_listing(
    rows: &[Value],
    include_source: bool,
    title: &str,
    notice: Option<&str>,
    resume_command: Option<&str>,
    translate: impl Fn(&str, Option<&str>) -> String,
) -> String {
    let note = notice.filter(|s| !s.is_empty());
    if rows.is_empty() {
        let mut lines = vec![translate("gateway.sessions.listing_empty", None)];
        if let Some(s) = note {
            lines.push(s.into());
        }
        return lines.join("\n");
    }
    let mut lines = vec![format!("📋 **{title}**"), String::new()];
    let mut number = 0;
    for row in rows {
        let current = crate::native::json_truthy(&row["is_current_session"]);
        let mark = if current {
            "•".into()
        } else {
            number += 1;
            format!("{number}.")
        };
        let text = |key: &str| row[key].as_str().unwrap_or("");
        let label = if text("title").is_empty() {
            "—"
        } else {
            text("title")
        };
        let mut line = format!("{mark} **{label}**");
        if current {
            line.push(' ');
            line.push_str(&translate("gateway.sessions.listing_current", None));
        }
        if include_source && !text("source").is_empty() {
            line.push_str(&format!(" `{}`", text("source")));
        }
        line.push_str(&format!(" — `{}`", text("id")));
        let preview: String = text("preview").chars().take(40).collect();
        if !preview.is_empty() {
            line.push_str(&format!(" — _{preview}_"));
        }
        lines.push(line);
    }
    lines.push(String::new());
    if let Some(s) = note {
        lines.push(s.into());
    }
    lines.push(
        if let Some(cmd) = resume_command.filter(|s| !s.is_empty()) {
            translate("gateway.sessions.listing_footer_pick", Some(cmd))
        } else {
            translate("gateway.sessions.listing_footer_ids", None)
        },
    );
    lines.push(translate("gateway.sessions.listing_footer_more", None));
    lines.join("\n")
}
crate::hermes_cli::config::readers! {
    SessionsCfg {
        show_subagents,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        is_current_session,
        preview || "",
        source || "",
        title,
    }
}

crate::native::inputs::required! {
    Flags {
        all,
        full,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    SessionsCfg {
        show_subagents,
    }
}

crate::native::inputs::checks! {
    Row {
        has_is_current_session ["is_current_session"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separators_around_search_are_not_part_of_the_query() {
        assert_eq!(
            parse_session_listing_parts(&["\u{1c}all", "find", " term\u{1e}"]),
            (true, false, String::new(), Some("term".into()))
        );
        let listing = Listing {
            search_query: Some("\u{1f}"),
            ..Default::default()
        };
        assert_eq!(listing.query().0.search_text, None);
        assert!(listing.select([json!({"id":"unnamed"})]).is_empty());
    }

    #[test]
    fn flags_and_numbering() {
        assert_eq!(
            parse_session_listing_parts(&["ls", "--full", "title", "all"]),
            (false, true, "title all".into(), None)
        );
        assert_eq!(
            parse_session_listing_parts(&["all", "find"]).3,
            Some(String::new())
        );
        let options = Listing {
            current_session_id: Some("now"),
            include_current_session: true,
            session_key: Some("lane"),
            ..Default::default()
        };
        let (q, w) = options.query();
        assert_eq!(q.session_key.as_deref(), Some("lane"));
        assert_eq!(w.limit, Some(40));
        let rows = options.select([
            json!({"id":"now"}),
            json!({"id":"skip"}),
            json!({"id":"x","title":"named"}),
        ]);
        let text =
            format_gateway_session_listing(&rows, false, "Sessions", None, None, |key, _| {
                key.into()
            });
        assert!(text.contains("• **—**"));
        assert!(text.contains("1. **named**"));
        assert_eq!(rows.len(), 2);
    }
}
