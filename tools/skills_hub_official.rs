pub fn clean_rel_parts(path: &str) -> Option<Vec<&str>> {
    if path.starts_with('/') || path.contains([':', '\\']) || path.chars().any(char::is_control) {
        return None;
    }
    let parts: Vec<_> = path
        .split('/')
        .filter(|s| !matches!(*s, "" | "."))
        .collect();
    (!parts.is_empty() && parts.iter().all(|p| !p.ends_with([' ', '.']))).then_some(parts)
}
pub fn strip_prefix(id: &str) -> &str {
    [
        "skills-sh/",
        "skills.sh/",
        "official/",
        "github/",
        "clawhub/",
    ]
    .iter()
    .find_map(|p| id.strip_prefix(p))
    .unwrap_or(id)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        description => "",
        identifier => "",
        name => "",
        resolved_github_id,
        source,
        tags => [],
        trust_level => "community",
    }
    Item {
        path => "",
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Upstream {
        path,
        repo,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Files {
        skill_md ["SKILL.md"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fm {
        description => "",
        metadata,
    }
    Upstream {
        path => "",
        repo => "",
    }
}

crate::native::inputs::checks! {
    Item {
        type_is_blob ["type"] eq => "blob",
    }
}

crate::native::inputs::normalized! {
    Upstream {
        path_strip ["path"] trim true false => "",
        repo_strip ["repo"] trim true false => "",
    }
}
