use super::skills_hub_models::SkillMeta;
fn terms(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect()
}
pub fn search_score(q: &str, skill: &SkillMeta) -> usize {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return 1;
    }
    let id = skill.identifier.to_lowercase();
    let name = skill.name.to_lowercase();
    let desc = skill.description.to_lowercase();
    let (a, b, t) = (terms(&id), terms(&name), terms(&q));
    let (ai, bi) = (a.join(" "), b.join(" "));
    let mut score: usize = [
        (140, q == id),
        (130, q == name),
        (125, ai == q),
        (120, bi == q),
        (95, ai.starts_with(&q)),
        (90, bi.starts_with(&q)),
        (70, !t.is_empty() && a.starts_with(&t)),
        (65, !t.is_empty() && b.starts_with(&t)),
        (40, id.contains(&q)),
        (35, name.contains(&q)),
        (10, desc.contains(&q)),
    ]
    .into_iter()
    .filter_map(|(n, hit)| hit.then_some(n))
    .sum();
    for word in t {
        score += 15 * usize::from(a.contains(&word))
            + 12 * usize::from(b.contains(&word))
            + 3 * usize::from(desc.contains(word));
    }
    score
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        items => [],
        latest_version ["latestVersion"],
        next_cursor ["nextCursor"],
        owner,
        skill,
        slug,
    }
    Item {
        description || "",
        display_name ["displayName"],
        name,
        slug,
        summary,
        tags => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    FileMeta {
        content,
        download_url ["downloadUrl"],
        name,
        path,
        raw_url ["rawUrl"],
        url,
    }
    SkillData {
        latest_version ["latestVersion"],
        tags,
    }
    VersionData {
        files,
        version => {},
    }
}

crate::native::inputs::required! {
    Data {
        latest_version ["latestVersion"],
        owner,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        owner ["owner"],
    }
    Files {
        skill_md ["SKILL.md"],
    }
    Merged {
        latest_version ["latestVersion"],
        owner ["owner"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    FileMeta {
        path_or_name ["path", "name"],
        rawurl_or_downloadurl_or_url ["rawUrl", "downloadUrl", "url"],
    }
    Item {
        displayname_or_name ["displayName", "name"],
        summary_or_description ["summary", "description"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Latest {
        version,
    }
    Owner {
        handle,
    }
    Tags {
        latest,
    }
    Vd {
        items,
    }
}

crate::native::inputs::assign! {
    Merged {
        set_latest_version ["latestVersion"],
        set_owner ["owner"],
    }
    Params {
        set_owner ["owner"],
    }
}

crate::native::inputs::checks! {
    Data {
        latest_version_is_not_null ["latestVersion"] ne => null,
    }
}
