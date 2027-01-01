//! Build local profile descriptions from an explicitly supplied response.
use super::kanban_specify::extract_json_blob;
use serde_json::{json, Value};
use std::path::Path;

pub const MAX_SKILLS_FOR_PROMPT: usize = 60;

pub fn collect_skills(home: &Path) -> Vec<String> {
    fn visit(root: &Path, dir: &Path, names: &mut Vec<String>) {
        for ent in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = ent.file_type() else { continue };
            let name = ent.file_name();
            if name.to_string_lossy().starts_with('.')
                || name == "node_modules"
                || name == "__pycache__"
            {
                continue;
            }
            if kind.is_dir() {
                visit(root, &ent.path(), names);
            } else if kind.is_file() && name == "SKILL.md" {
                let Ok(rel) = dir.strip_prefix(root) else {
                    continue;
                };
                let mut parts = rel.iter();
                if let Some(first) = parts.next() {
                    let mut label = first.to_string_lossy().into_owned();
                    if let Some(last) = parts.next_back() {
                        label.push('/');
                        label.push_str(&last.to_string_lossy());
                    }
                    names.push(label);
                }
            }
        }
    }
    let root = home.join("skills");
    let mut names = Vec::new();
    if root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        visit(&root, &root, &mut names);
    }
    names.sort();
    names
}

pub fn sample_skills(names: &[String]) -> Vec<&str> {
    let count = names.len().min(MAX_SKILLS_FOR_PROMPT);
    (0..count)
        .map(|i| names[i * names.len() / count].as_str())
        .collect()
}

pub fn description_request(
    name: &str,
    model: &str,
    provider: &str,
    skills: &[String],
    timeout: u64,
) -> Value {
    let data = json!({"name":name,"model":model,"provider":provider,"skill_count":skills.len(),"skills":sample_skills(skills)});
    json!({"task":"profile_describer","temperature":0.3,"max_tokens":400,
        "timeout":if timeout == 0 { 60 } else { timeout },
        "messages":[{"role":"system","content":"Describe this Amateras profile for task routing. Lead with its strongest demonstrated skills. Return a JSON object containing only description, one or two concrete sentences of at most 280 characters."},
            {"role":"user","content":data.to_string()}]})
}

pub fn needs_description(meta: &Value) -> bool {
    meta["description_auto"] == true
        || meta["description"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
}

pub fn describe_profile(
    meta: &mut Value,
    raw: &str,
    overwrite: bool,
) -> Result<String, &'static str> {
    if !meta.is_object() || (!overwrite && !needs_description(meta)) {
        return Err("profile metadata unavailable or manually authored");
    }
    let parsed = extract_json_blob(raw);
    let text = if let Some(obj) = &parsed {
        obj["description"]
            .as_str()
            .ok_or("missing description")?
            .trim()
    } else {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix("\x60\x60\x60")
            .unwrap_or(trimmed)
            .trim_start();
        if body
            .trim_start_matches(|c: char| c.is_ascii_alphabetic())
            .trim_start()
            .starts_with('{')
        {
            return Err("malformed description JSON");
        }
        trimmed.split("\n\n").next().unwrap_or("")
    };
    if text.is_empty() {
        return Err("empty profile description");
    }
    let description: String = text.chars().take(280).collect();
    meta["description"] = json!(description);
    meta["description_auto"] = json!(true);
    Ok(description)
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DescribeOutcome {
        profile_name: String,
        ok: bool,
        reason: String => "",
        description: Option<String> => null,
    }
}

crate::native::patterns::compiled!(FENCE_PATTERN, r#"(?mi)^```(?:json)?\s*|\s*```$"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        description,
        description_auto,
    }
    Parsed {
        description,
    }
}

crate::native::inputs::checks! {
    Existing {
        has_description ["description"] truthy,
        has_description_auto ["description_auto"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_manual_descriptions_and_rejects_truncation() {
        let mut meta = json!({"description":"manual"});
        assert!(describe_profile(&mut meta, "other", false).is_err());
        assert!(describe_profile(&mut meta, "{ \"description\":", true).is_err());
        assert_eq!(meta["description"], "manual");
        assert_eq!(
            describe_profile(&mut meta, "first\n\nsecond", true).unwrap(),
            "first"
        );
        assert_eq!(
            describe_profile(&mut meta, &"語".repeat(281), false)
                .unwrap()
                .chars()
                .count(),
            280
        );
    }

    #[test]
    fn samples_entire_skill_list() {
        let names: Vec<_> = (0..120).map(|n| n.to_string()).collect();
        assert_eq!(sample_skills(&names)[59], "118");
        assert!(sample_skills(&[]).is_empty());
    }
}
