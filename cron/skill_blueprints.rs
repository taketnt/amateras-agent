//! Read explicitly installed skill metadata. Parsing never creates a job.
use super::{
    jobs_normalize::{truthy, value_text},
    suggestions::{Suggestion, SuggestionStore},
};
use serde_json::{json, Value};
use std::{fs, io, path::Path};

#[derive(Debug, Clone, PartialEq)]
pub struct BlueprintSpec {
    pub skill_name: String,
    pub schedule: String,
    pub deliver: String,
    pub prompt: Option<String>,
    pub no_agent: bool,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub enabled_toolsets: Option<Vec<String>>,
    pub raw: Value,
}

/// Supply a safe frontmatter decoder from the host. Legacy metadata is read
/// solely for compatibility with existing installations.
pub fn parse_blueprint(
    text: &str,
    decode: impl FnOnce(&str) -> Option<Value>,
) -> Result<Option<BlueprintSpec>, String> {
    let Some(rest) = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .strip_prefix("---")
    else {
        return Ok(None);
    };
    let Some((header, _)) = rest.split_once("\n---") else {
        return Ok(None);
    };
    let Some(data) = decode(header) else {
        return Ok(None);
    };
    let Some(raw) = data
        .pointer("/metadata/amateras/blueprint")
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    if !raw.is_object() {
        return Err("blueprint must be a mapping".into());
    }
    let schedule = raw["schedule"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or("blueprint.schedule is required and must be non-empty")?;
    let deliver = raw["deliver"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("origin");
    let enabled_toolsets = match &raw["enabled_toolsets"] {
        Value::Null => None,
        Value::Array(v) => Some(v.iter().map(value_text).collect()),
        _ => return Err("blueprint.enabled_toolsets must be a list when present".into()),
    };
    let optional = |key: &str| {
        raw.get(key)
            .filter(|v| truthy(v))
            .map(|v| value_text(v).trim().to_owned())
    };
    Ok(Some(BlueprintSpec {
        skill_name: data["name"].as_str().unwrap_or_default().trim().into(),
        schedule: schedule.into(),
        deliver: deliver.into(),
        prompt: raw.get("prompt").filter(|v| !v.is_null()).map(value_text),
        no_agent: truthy(&raw["no_agent"]),
        model: optional("model"),
        provider: optional("provider"),
        enabled_toolsets,
        raw: raw.clone(),
    }))
}

pub fn blueprint_spec_for_installed(
    root: &Path,
    name: &str,
    decode: impl Fn(&str) -> Option<Value>,
) -> Result<Option<BlueprintSpec>, String> {
    if name.is_empty() || name.contains(['/', '\\']) || matches!(name, "." | "..") {
        return Ok(None);
    }
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            if !file.file_type().is_ok_and(|f| f.is_dir()) {
                continue;
            }
            let path = file.path();
            if file.file_name() == name {
                let md = path.join("SKILL.md");
                if md.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    if let Ok(body) = fs::read_to_string(md) {
                        if let Some(mut spec) = parse_blueprint(&body, &decode)? {
                            if spec.skill_name.is_empty() {
                                spec.skill_name = name.into()
                            }
                            return Ok(Some(spec));
                        }
                    }
                }
            }
            dirs.push(path);
        }
    }
    Ok(None)
}

pub fn blueprint_to_job_spec(spec: &BlueprintSpec, name: Option<&str>) -> Value {
    let default = format!("blueprint:{}", spec.skill_name);
    json!({"prompt":spec.prompt,"schedule":spec.schedule,"name":name.filter(|n|!n.is_empty()).unwrap_or(&default),
        "deliver":spec.deliver,"skills":(!spec.skill_name.is_empty()).then_some([&spec.skill_name]),
        "model":spec.model,"provider":spec.provider,"enabled_toolsets":spec.enabled_toolsets,"no_agent":spec.no_agent})
}

pub fn register_blueprint_suggestion(
    store: &SuggestionStore,
    spec: &BlueprintSpec,
) -> io::Result<Option<Value>> {
    if spec.skill_name.is_empty() {
        return Ok(None);
    }
    let target = if spec.deliver == "origin" {
        String::new()
    } else {
        format!(", delivering to {}", spec.deliver)
    };
    store.add_suggestion(Suggestion {
        title: &format!("Schedule '{}'", spec.skill_name),
        description: &format!(
            "The '{}' blueprint runs on schedule {}{target}.",
            spec.skill_name, spec.schedule
        ),
        job_spec: blueprint_to_job_spec(spec, None),
        dedup_key: &format!("blueprint:{}:{}", spec.skill_name, spec.schedule),
        source: "blueprint",
        requested: false,
    })
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    BlueprintSpec {
        skill_name,
        schedule,
        deliver => "origin",
        prompt => null,
        no_agent => false,
        model => null,
        provider => null,
        enabled_toolsets => null,
        raw => {},
    }
}

crate::native::failure::named! {
    BlueprintError: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    @module option_inputs;
    Blueprint {
        enabled_toolsets,
        model,
        no_agent => false,
        prompt,
        provider,
        schedule => "",
    }
    Fm {
        metadata,
        name => "",
    }
}

crate::native::inputs::normalized! {
    Blueprint {
        schedule_strip ["schedule"] trim true false => "",
    }
    Fm {
        name_strip ["name"] trim true false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_automatic_creation_or_toolset_widening() {
        let raw="\u{feff}---\n{\"name\":\"local\",\"metadata\":{\"amateras\":{\"blueprint\":{\"schedule\":\"0 10 * * *\",\"enabled_toolsets\":[]}}}}\n---\n";
        let spec = parse_blueprint(raw, |s| serde_json::from_str(s).ok())
            .unwrap()
            .unwrap();
        let job = blueprint_to_job_spec(&spec, None);
        assert_eq!(job["skills"], json!(["local"]));
        assert_eq!(job["enabled_toolsets"], json!([]));
        assert_eq!(job["deliver"], "origin");
    }
}
