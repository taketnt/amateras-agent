//! Read-only operations over a caller-owned catalog. The model supplies a
//! name and an optional relative path, never a search root or trust policy.
use crate::agent::{
    skill_preprocessing::substitute_template_vars,
    skill_utils::{
        parse_frontmatter, read_skill_file, valid_identifier, Catalog, LookupError, Skill, Tier,
        SUPPORT,
    },
};
use crate::approval::threat_patterns::scan_for_threats;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

pub fn skills_list(catalog: &Catalog, category: Option<&str>) -> Value {
    let mut rows=catalog.visible().filter(|e|category.is_none_or(|c|category_of(e)==c))
        .map(|e|json!({"name":e.load_name,"description":e.description,"category":category_of(e),
            "source":match e.tier{Tier::Project=>"project",Tier::Local=>"local",Tier::Create=>"create_dir",Tier::External=>"external"}}))
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!({"success":true,"count":rows.len(),"skills":rows})
}
fn category_of(e: &Skill) -> &str {
    if e.category.is_empty() {
        &e.relative
    } else {
        &e.category
    }
}
pub(super) fn support_path(path: &str) -> bool {
    if !valid_identifier(path)
        || !path
            .split_once('/')
            .is_some_and(|(group, _)| SUPPORT.contains(&group))
    {
        return false;
    }
    !path.split('/').any(|s| {
        let lower = s.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "credentials"
                | "credentials.json"
                | "auth.json"
                | "id_rsa"
                | "id_ed25519"
                | "secrets.json"
                | "token.json"
                | "skill.md"
        ) || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|suffix| lower.ends_with(suffix))
    })
}
fn linked_files(root: &Path) -> Value {
    let mut out = BTreeMap::<&str, Vec<String>>::new();
    let mut budget = 2048usize;
    for group in SUPPORT {
        let mut dirs = vec![root.join(group)];
        while let Some(dir) = dirs.pop() {
            if dir.canonicalize().as_deref().ok() != Some(dir.as_path()) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for item in entries {
                if budget == 0 {
                    return Value::Null;
                }
                budget -= 1;
                let Ok(item) = item else { continue };
                let path = item.path();
                let Some(rel) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                    continue;
                };
                if !support_path(rel) {
                    continue;
                }
                let Ok(kind) = item.file_type() else { continue };
                if kind.is_dir() {
                    dirs.push(path)
                } else if kind.is_file() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if !item
                            .metadata()
                            .is_ok_and(|m| m.nlink() == 1 && m.len() <= 1_048_576)
                        {
                            continue;
                        }
                    }
                    out.entry(group).or_default().push(rel.to_owned())
                }
            }
        }
    }
    for files in out.values_mut() {
        files.sort()
    }
    if out.is_empty() {
        Value::Null
    } else {
        json!(out)
    }
}
fn tags(meta: &Value, key: &str) -> Vec<String> {
    let preferred = &meta["metadata"]["hermes"][key];
    let val = if preferred.is_null() {
        &meta[key]
    } else {
        preferred
    };
    val.as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(val))
        .iter()
        .filter_map(Value::as_str)
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn vetted(raw: &str) -> Result<(), LookupError> {
    if scan_for_threats(raw, "context").is_ok_and(|hits| hits.is_empty()) {
        Ok(())
    } else {
        Err(LookupError::Refused)
    }
}
pub(crate) fn load(
    catalog: &Catalog,
    name: &str,
    session: Option<&str>,
    templates: bool,
) -> Result<String, LookupError> {
    let skill = catalog.resolve(name)?;
    let dir = skill.directory();
    let raw = read_skill_file(&dir.join("SKILL.md"))?;
    let current: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
    if current != skill.digest {
        return Err(LookupError::Changed);
    }
    let text = if templates {
        substitute_template_vars(&raw, Some(&dir), session)
    } else {
        raw
    };
    vetted(&text)?;
    Ok(text)
}

pub fn skill_view(
    catalog: &Catalog,
    name: &str,
    file: Option<&str>,
    session: Option<&str>,
    templates: bool,
) -> Result<Value, LookupError> {
    let skill = catalog.resolve(name)?;
    let dir = skill.directory();
    let raw = load(catalog, name, session, templates)?;
    if let Some(path) = file.filter(|p| !p.is_empty()) {
        if !support_path(path) {
            return Err(LookupError::Invalid);
        }
        let text = read_skill_file(&dir.join(path))?;
        vetted(&text)?;
        return Ok(json!({"success":true,"name":skill.name,"file_path":path,"content":text}));
    }
    let (meta, _) = parse_frontmatter(&raw).ok_or(LookupError::Changed)?;
    let linked = linked_files(&dir);
    let required = super::skills_tool_setup::required_environment_variables(&meta);
    let mut value = json!({"success":true,"name":skill.name,"description":skill.description,
        "path":format!("{}/SKILL.md",skill.relative),"skill_dir":dir,"content":raw,
        "tags":tags(&meta,"tags"),"related_skills":tags(&meta,"related_skills"),"linked_files":linked});
    if !required.is_empty() {
        value["required_environment_variables"] = json!(required);
    }
    for key in ["compatibility", "metadata"] {
        if let Some(v) = meta.get(key) {
            value[key] = v.clone()
        }
    }
    Ok(value)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_PLATFORM", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    SkillsCfg {
        disabled => [],
    }
}

pub fn matches_local_posix_filesystems(value: &str) -> bool {
    matches!(
        value,
        "ext2"
            | "ext3"
            | "ext4"
            | "xfs"
            | "btrfs"
            | "zfs"
            | "tmpfs"
            | "overlay"
            | "apfs"
            | "hfs"
            | "ufs"
    )
}

crate::native::inputs::fields! {
    Args {
        category,
        file_path,
        name => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        bare_name,
    }
}

pub const SKILLS_CACHE_TTL_SECONDS: f64 = 30.0;
pub const SIGNATURE_MAX_DEPTH: usize = 6;
pub const PARSE_MEMO_MAX: usize = 4096;
pub const NAME_STAT_CACHE_MAX: usize = 4096;
pub const NAME_BLOCK_MAX_CHARS: usize = 64 * 1024;
pub const NAME_STAT_TTL_S: f64 = 300.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        name,
        success,
    }
}

crate::native::inputs::required! {
    CaptureResult {
        gateway_setup_hint,
        missing_names,
    }
    Frontmatter {
        compatibility,
    }
    PluginSkill {
        name,
    }
    Row {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        plugin_key,
    }
    Frontmatter {
        compatibility,
        deps || [],
        description => "",
        metadata,
    }
    Kw {
        session_id,
        task_id,
    }
    SkillsCfg {
        disabled => [],
    }
}

crate::native::inputs::edits! {
    PluginSkill {
        pop_frontmatter remove ["frontmatter"] => {},
    }
}

crate::native::inputs::assign! {
    Extras {
        set_env_passthrough_refused ["env_passthrough_refused"],
        set_gateway_setup_hint ["gateway_setup_hint"],
        set_setup_help ["setup_help"],
        set_setup_note ["setup_note"],
    }
    Result {
        set_compatibility ["compatibility"],
        set_deps_note ["deps_note"],
        set_metadata ["metadata"],
    }
}

crate::native::inputs::checks! {
    Frontmatter {
        has_compatibility ["compatibility"] truthy,
    }
}
