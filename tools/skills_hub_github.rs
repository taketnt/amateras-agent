pub fn split_repo_id(id: &str) -> Option<(&str, &str)> {
    let (owner, tail) = id.split_once('/')?;
    let (repo, path) = tail.split_once('/')?;
    if ![owner, repo].into_iter().all(|s| {
        !s.is_empty()
            && !s.starts_with('.')
            && !s.ends_with('.')
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    }) {
        return None;
    }
    if !path.is_empty() {
        super::skills_hub_official::clean_rel_parts(path)?;
    }
    Some((&id[..owner.len() + 1 + repo.len()], path))
}
pub fn skill_file_path(path: &str, file: &str) -> Option<String> {
    let raw = if path.is_empty() {
        file.to_owned()
    } else {
        format!("{path}/{file}")
    };
    Some(super::skills_hub_official::clean_rel_parts(&raw)?.join("/"))
}
pub fn rate_limited(status: u16, remaining: Option<&str>) -> bool {
    status == 429 || status == 403 && remaining == Some("0")
}

pub fn lookup_github_tap_providers(key: &str) -> Option<&'static str> {
    match key {
        "openai/skills" => Some("OpenAI"),
        "anthropics/skills" => Some("Anthropic"),
        "huggingface/skills" => Some("HuggingFace"),
        "nvidia/skills" => Some("NVIDIA"),
        "voltagent/awesome-agent-skills" => Some("VoltAgent"),
        "garrytan/gstack" => Some("gstack"),
        "minimax-ai/cli" => Some("MiniMax"),
        "wandb/skills" => Some("Weights & Biases"),
        "qdrant/skills" => Some("Qdrant"),
        "pinecone-io/skills" => Some("Pinecone"),
        "makenotion/skills" => Some("Notion"),
        "airtable/skills" => Some("Airtable"),
        "shopify/shopify-ai-toolkit" => Some("Shopify"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        groupings,
    }
    Entry {
        mode,
        path => "",
        type_field ["type"],
    }
    Item {
        mode,
        path => "",
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    RepoData {
        default_branch => "main",
    }
    TreeData {
        sha,
        tree => [],
        truncated,
    }
}

crate::native::inputs::required! {
    Entry {
        name,
    }
    Fm {
        tags,
    }
    Tap {
        repo,
    }
    TreeData {
        sha,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fm {
        description => "",
        tags,
    }
    Group {
        skills,
        title,
    }
    Tap {
        bucket,
        path => "",
    }
}

crate::native::inputs::checks! {
    Entry {
        mode_is_120000 ["mode"] eq => "120000",
        mode_is_not_120000 ["mode"] ne => "120000",
        type_is_blob ["type"] eq => "blob",
        type_is_not_blob ["type"] ne => "blob",
        type_is_not_dir ["type"] ne => "dir",
    }
    Item {
        mode_is_not_120000 ["mode"] ne => "120000",
        type_is_blob ["type"] eq => "blob",
    }
    TreeData {
        has_truncated ["truncated"] truthy,
    }
}
