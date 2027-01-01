pub fn normalize_identifier(raw: &str) -> &str {
    ["skills-sh/", "skills.sh/", "skils-sh/", "skils.sh/"]
        .iter()
        .find_map(|p| raw.strip_prefix(p))
        .unwrap_or(raw)
}
pub fn candidate_identifiers(id: &str) -> Vec<String> {
    let id = normalize_identifier(id);
    let Some((repo, path)) = super::skills_hub_github::split_repo_id(id) else {
        return vec![id.into()];
    };
    ["", "skills/", ".agents/skills/", ".claude/skills/"]
        .iter()
        .map(|prefix| format!("{repo}/{prefix}{path}"))
        .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        skills => [],
    }
    Entry {
        type_field ["type"],
    }
    Item {
        id,
        installs,
        name,
        skill_id ["skillId"],
        source,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        body_summary,
        weekly_installs,
    }
}

crate::native::inputs::required! {
    Entry {
        name,
    }
}

crate::native::inputs::assign! {
    Metadata {
        set_repo_url ["repo_url"],
    }
}

crate::native::inputs::checks! {
    Entry {
        type_is_not_dir ["type"] ne => "dir",
    }
}
