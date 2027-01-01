//! Only explicit template variables are interpolated. Inline commands are
//! inert text, even when an imported profile previously enabled them.
use std::path::Path;

pub fn substitute_template_vars(
    content: &str,
    dir: Option<&Path>,
    session: Option<&str>,
) -> String {
    // Keep the original document intact if expansion would exceed the budget.
    const MAX_RENDERED: usize = 2 * 1024 * 1024;
    let usable =
        |s: &&str| !s.is_empty() && s.len() <= MAX_RENDERED && !s.chars().any(char::is_control);
    let directory = dir.and_then(Path::to_str).filter(usable);
    let session = session.filter(usable);
    let mut rendered = String::with_capacity(content.len());
    let mut rest = content;
    while let Some((prefix, tail)) = rest.split_once("${") {
        rendered.push_str(prefix);
        let value = if let Some(next) = tail.strip_prefix("HERMES_SKILL_DIR}") {
            rest = next;
            directory
        } else if let Some(next) = tail.strip_prefix("HERMES_SESSION_ID}") {
            rest = next;
            session
        } else {
            rendered.push_str("${");
            rest = tail;
            continue;
        };
        if let Some(s) = value {
            if rendered
                .len()
                .saturating_add(s.len())
                .saturating_add(rest.len())
                > MAX_RENDERED
            {
                return content.to_owned();
            }
            rendered.push_str(s)
        } else {
            rendered.push_str("${");
            rendered.push_str(&tail[..tail.len() - rest.len()])
        }
    }
    rendered.push_str(rest);
    rendered
}

crate::hermes_cli::config::readers! {
    Cfg {
        template_vars => true,
        inline_shell => false,
        inline_shell_timeout => 10,
    }
}

crate::native::patterns::compiled!(INLINE_SHELL_PATTERN, r#"!`([^`\n]+)`"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        install_path || "",
        trust_level,
    }
}

pub const INLINE_SHELL_MAX_OUTPUT: usize = 4000;

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        inline_shell => false,
        inline_shell_timeout => 10,
        template_vars => true,
    }
}

crate::native::inputs::checks! {
    Entry {
        trust_level_is_community ["trust_level"] eq => "community",
    }
}
