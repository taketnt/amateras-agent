//! Restore built-in commands from their stored model-facing prompt markers.
fn between<'a>(text: &'a str, a: &str, b: &str) -> &'a str {
    text.split_once(a)
        .and_then(|(_, s)| s.rsplit_once(b))
        .map_or("", |(s, _)| s.trim())
}
pub fn split_leading_refs(text: &str) -> (&str, &str) {
    let mut rest = text;
    while let Some((line, tail)) = rest.split_once('\n') {
        if !["@image:", "@file:", "@url:"].iter().any(|p| {
            line.len() > p.len()
                && line
                    .get(..p.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(p))
        }) {
            break;
        }
        rest = tail;
    }
    if text.len() != rest.len() {
        rest = rest.trim_start_matches('\n')
    }
    text.split_at(text.len() - rest.len())
}
fn split_trailing(text: &str) -> (&str, &str) {
    let trimmed = text.trim_end();
    let mut rest = trimmed;
    while let Some((before, line)) = rest.rsplit_once('\n') {
        if ![
            "@image:",
            "@file:",
            "[Image attached: ",
            "[Image attached at: ",
            "[Audio attached: ",
            "[Audio attached at: ",
            "[Video attached: ",
            "[Video attached at: ",
            "[Video frames from ",
            "[screenshot",
        ]
        .iter()
        .any(|p| line.starts_with(p) && line.len() > p.len())
        {
            break;
        }
        rest = before.trim_end_matches('\n');
    }
    if rest.len() == trimmed.len() {
        (text, "")
    } else {
        trimmed.split_at(rest.len())
    }
}
fn blueprint(s: &str) -> Option<&str> {
    let (first, rest) = s
        .strip_prefix("Set up the '")?
        .split_once("' automation for me (automation blueprint '")?;
    let (name, tail) = rest.split_once("'). ")?;
    if first.contains('\n') || name.is_empty() || name.contains(['\n', '\'']) {
        return None;
    }
    let (before, _) = tail
        .split_once("Ask me for each of these, one at a time, offering the default in brackets")?;
    (before.ends_with(char::is_whitespace) && !before.trim_end().contains('\n')).then_some(name)
}
pub fn typed_prompt_command(content: &str) -> Option<String> {
    let (lead, rest) = split_leading_refs(content);
    let (prompt, trail) = split_trailing(rest);
    let (command, text) = if let Some(name) = blueprint(prompt) {
        ("/blueprint", name)
    } else if prompt.strip_prefix("[/plan — plan mode]").is_some_and(|s| {
        s.starts_with(char::is_whitespace)
            && s.trim_start()
                .starts_with("For this turn, you are in PLAN MODE")
    }) {
        (
            "/plan",
            between(
                prompt,
                "\nTask to plan:\n",
                "\n\nWrite the plan for an implementer with zero context",
            ),
        )
    } else if prompt.starts_with("[/learn] The user wants you to learn a reusable skill from") {
        let request = between(
            prompt,
            "\n\nTHE REQUEST:\n",
            "\n\nThe request is open-ended and may mix two kinds of content",
        );
        (
            "/learn",
            if request
                .starts_with("the workflow we just went through in this conversation — review ")
            {
                ""
            } else {
                request
            },
        )
    } else if prompt
        .strip_prefix("[/init] The user wants you to ")
        .is_some_and(|s| {
            s.starts_with("generate an AGENTS.md") || s.starts_with("UPDATE the existing AGENTS.md")
        })
    {
        let notes=prompt.rsplit_once("\nUSER NOTES — honor these while authoring (they override the defaults above where they conflict):\n").map_or("",|(_,n)|n.split("\n\n--- Attached Context ---\n").next().unwrap_or("").trim());
        ("/init", notes)
    } else {
        return None;
    };
    Some(format!(
        "{lead}{command}{}{text}{trail}",
        if text.is_empty() { "" } else { " " }
    ))
}

crate::native::patterns::compiled!(
    LEARN_PATTERN,
    r#"\A(?:\[/learn\] The user wants you to learn a reusable skill from)"#
);

crate::native::patterns::compiled!(
    INIT_PATTERN,
    r#"\A(?:\[/init\] The user wants you to (?:generate an|UPDATE the existing) AGENTS\.md)"#
);

crate::native::patterns::compiled!(
    LEADING_REFS_PATTERN,
    r#"(?i)\A(?:(?:@(?:image|file|url):[^\n]+\n)+\n*)"#
);
