//! Parse identifiers only. A caller must authorize each network destination separately.
pub fn well_known_identifier(id: &str) -> Option<(String, String)> {
    let bare = id.strip_prefix("well-known:").unwrap_or(id);
    let (url, fragment) = bare.split_once('#').unwrap_or((bare, ""));
    if !url.starts_with("https://")
        || url.contains(['?', '%'])
        || super::skills_hub_official::clean_rel_parts(url.trim_start_matches("https://"))
            .is_none_or(|p| p.len() < 2)
        || !crate::plugins::web::_common::public_web_url(url)
    {
        return None;
    }
    let (base, name) = if let Some(base) = url.strip_suffix("/index.json") {
        (base, fragment)
    } else {
        let url = url
            .strip_suffix("/SKILL.md")
            .unwrap_or(url)
            .trim_end_matches('/');
        if bare == id && !url.contains("/.well-known/skills/") {
            return None;
        }
        url.rsplit_once('/')?
    };
    if !crate::agent::skill_utils::valid_identifier(name) || name.contains(['/', '#', '?', '%']) {
        return None;
    }
    Some((format!("{base}/{name}"), name.into()))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        skill_md_url ["skillMdUrl"],
        skills => [],
    }
    Entry {
        name,
    }
    Item {
        category => "",
        description => "",
        hostname => "",
        install_count ["installCount"] => 0,
        name => "",
        proxies => false,
        recommended_method ["recommendedMethod"] => "",
        slug => "",
        source_url ["sourceUrl"] => "",
        tags => [],
        title => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    AgentData {
        config => {},
        identifier => "lobehub-agent",
    }
    Meta {
        description => "",
        tags => [],
    }
}

crate::native::inputs::required! {
    Item {
        slug,
    }
    Parsed {
        base_url,
        index_url,
        skill_name,
        skill_url,
        skills,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Downloaded {
        skill_md ["SKILL.md"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agent {
        identifier => "",
    }
    Fm {
        name,
    }
}
