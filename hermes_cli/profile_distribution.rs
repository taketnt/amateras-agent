//! Offline distribution installation. Git materialization and YAML decoding
//! happen in an approved host. Changes are made to an isolated staging tree.
use super::profile_transfer::{safe_member, valid_name};
use crate::cron::job_definition::{import_job_definitions, JobStore};
use crate::utils::files::{atomic_json_write, atomic_write_text};
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const MANIFEST_FILENAME: &str = "distribution.yaml";
pub const ENV_TEMPLATE_FILENAME: &str = ".env.template";
pub const ENV_EXAMPLE_FILENAME: &str = ".env.EXAMPLE";

fn version(s: &str) -> Result<[u64; 3], String> {
    let mut v = [0; 3];
    let base = s
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    for (i, part) in base.split('.').take(3).enumerate() {
        v[i] = part.parse().map_err(|_| "invalid distribution version")?;
    }
    Ok(v)
}

pub fn check_requires(spec: &str, current: &str) -> Result<(), String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(());
    }
    let op = [">=", "<=", "==", "!=", ">", "<"]
        .into_iter()
        .find(|op| spec.starts_with(*op))
        .unwrap_or("");
    let target = version(&spec[op.len()..])?;
    let v = version(current)?;
    let ok = match op {
        "<=" => v <= target,
        "==" => v == target,
        "!=" => v != target,
        ">" => v > target,
        "<" => v < target,
        _ => v >= target,
    };
    ok.then_some(())
        .ok_or_else(|| format!("requires Amateras {spec}"))
}

pub struct InstallPlan {
    pub manifest: Value,
    pub target: PathBuf,
    pub existing: bool,
    pub preserves_config: bool,
    pub files: Vec<String>,
    pub jobs: Map<String, Value>,
    pub template: String,
    staged: PathBuf,
}

fn owned(rel: &str, declared: &[String]) -> bool {
    let lower = rel.to_ascii_lowercase();
    let first = lower.split('/').next().unwrap_or("");
    safe_member(rel)
        && !matches!(
            first,
            "memories"
                | "sessions"
                | "plans"
                | "workspace"
                | "home"
                | "backups"
                | "cache"
                | "local"
                | "logs"
                | "config.yaml.lock"
                | "state"
                | "runtime"
                | "locks"
                | "pending"
                | "distribution.yaml"
        )
        && !lower.contains("consent")
        && !lower.ends_with(".db")
        && !lower.ends_with(".lock")
        && (first != "cron" || rel == "cron/jobs.json")
        && (declared.is_empty()
            || declared.iter().any(|p| {
                p == rel
                    || rel
                        .strip_prefix(p.as_str())
                        .is_some_and(|s| s.starts_with('/'))
            }))
}

fn template(manifest: &Value) -> Result<String, String> {
    let mut result =
        "# Environment variables required by this Amateras distribution.\n\n".to_owned();
    if manifest["env_requires"].is_null() {
        return Ok(result);
    }
    for req in manifest["env_requires"]
        .as_array()
        .ok_or("invalid environment requirements")?
    {
        let k = req["name"].as_str().ok_or("missing variable name")?.trim();
        if k.is_empty()
            || k.as_bytes()[0].is_ascii_digit()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("invalid environment name".into());
        }
        if let Some(s) = req["description"].as_str() {
            for line in s.lines() {
                result.push_str(&format!("# {line}\n"));
            }
        }
        let optional = req["required"] == false;
        result.push_str(if optional {
            "# (optional)\n# "
        } else {
            "# (required)\n"
        });
        result.push_str(&format!("{k}=\n\n"));
    }
    Ok(result)
}

pub fn plan_install(
    stage: &Path,
    profiles: &Path,
    data: &Value,
    name: Option<&str>,
    current: &str,
    installed_at: &str,
    force_config: bool,
) -> Result<InstallPlan, String> {
    if !stage.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !profiles.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return Err("expected local directories".into());
    }
    let original = data["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("missing distribution name")?;
    let canon = valid_name(name.unwrap_or(original).trim()).ok_or("reserved or invalid name")?;
    let spec = data
        .get("amateras_requires")
        .or_else(|| data.get("hermes_requires"))
        .map(|v| v.as_str().ok_or("invalid version requirement"))
        .transpose()?
        .unwrap_or("");
    check_requires(spec, current)?;
    let mut declared = Vec::new();
    if !data["distribution_owned"].is_null() {
        for p in data["distribution_owned"]
            .as_array()
            .ok_or("expected a path list")?
        {
            let key = p.as_str().ok_or("invalid ownership path")?.trim();
            if !safe_member(key) {
                return Err("unsafe ownership path".into());
            }
            declared.push(key.to_owned());
        }
    }
    let target = profiles.join(&canon);
    let existing = match target.symlink_metadata() {
        Ok(m) if m.is_dir() => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        _ => return Err("unsafe target".into()),
    };
    let template = template(data)?;
    let mut manifest = json!({"name":canon,"version":data["version"].as_str().unwrap_or("0.1.0"),
        "installed_at":installed_at,"amateras_requires":spec,"distribution_owned":declared});
    for key in ["author", "description", "license", "env_requires"] {
        if let Some(v) = data.get(key) {
            manifest[key] = v.clone();
        }
    }
    if let Some(reqs) = manifest["env_requires"].as_array_mut() {
        for req in reqs {
            if let Some(obj) = req.as_object_mut() {
                obj.remove("default");
            }
        }
    }
    let mut plan = InstallPlan {
        manifest,
        target,
        existing,
        preserves_config: existing && !force_config,
        files: vec![],
        jobs: Map::new(),
        template,
        staged: stage.to_owned(),
    };
    let mut stack = vec![stage.to_owned()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let path = item.map_err(|e| e.to_string())?.path();
            let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                return Err("links and devices are forbidden".into());
            }
            let rel = path
                .strip_prefix(stage)
                .map_err(|_| "outside distribution")?
                .to_str()
                .ok_or("invalid filename")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if !owned(&rel, &declared)
                || (plan.preserves_config && rel.eq_ignore_ascii_case("config.yaml"))
            {
                continue;
            }
            if rel == "cron/jobs.json" {
                let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
                let store: Value = serde_json::from_str(&text).map_err(|_| "invalid cron store")?;
                for job in store
                    .get("jobs")
                    .unwrap_or(&store)
                    .as_array()
                    .ok_or("invalid cron jobs")?
                {
                    let id = job["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("missing job id")?;
                    plan.jobs.insert(id.into(), job.clone());
                }
            } else {
                plan.files.push(rel);
            }
        }
    }
    plan.files.sort();
    Ok(plan)
}

/// Only use a disposable clone of the recipient. The host must review untrusted
/// content, reset local consent and publish the clone only after success.
pub fn install_distribution(
    plan: &InstallPlan,
    scratch: &Path,
    cron: &impl JobStore,
    approve: impl FnOnce(&InstallPlan) -> bool,
) -> Result<(), String> {
    if !approve(plan)
        || !scratch.symlink_metadata().is_ok_and(|m| m.is_dir())
        || scratch.canonicalize().ok() == plan.target.canonicalize().ok()
    {
        return Err("installation requires approved private staging".into());
    }
    for rel in &plan.files {
        if !owned(rel, &[]) {
            return Err("invalid distribution member".into());
        }
        let source = plan.staged.join(rel);
        if !source.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("unsafe source".into());
        }
        let mut dest = scratch.to_owned();
        for part in rel.split('/') {
            dest.push(part);
            match dest.symlink_metadata() {
                Ok(m) if m.is_symlink() => return Err("linked installation target".into()),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
        let bytes = fs::read(source).map_err(|e| e.to_string())?;
        fs::create_dir_all(dest.parent().ok_or("invalid destination")?)
            .map_err(|e| e.to_string())?;
        crate::utils::files::atomic_write_bytes(&dest, &bytes).map_err(|e| e.to_string())?;
    }
    for file in [MANIFEST_FILENAME, ENV_TEMPLATE_FILENAME] {
        if scratch.join(file).is_symlink() {
            return Err("linked metadata".into());
        }
    }
    if !plan.jobs.is_empty() {
        import_job_definitions(
            cron,
            &plan.jobs,
            "Installed from a distribution. Review before resuming.",
        )?;
    }
    atomic_write_text(&scratch.join(ENV_TEMPLATE_FILENAME), &plan.template)
        .map_err(|e| e.to_string())?;
    // JSON is also valid YAML.
    atomic_json_write(&scratch.join(MANIFEST_FILENAME), &plan.manifest).map_err(|e| e.to_string())
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct EnvRequirement {
        name: String,
        description: String => "",
        required: bool => true,
        default: Option<String> => null,
    }
}

crate::native::failure::named! {
    DistributionError: ["Exception"],
}

crate::native::patterns::compiled!(
    VERSION_OP_PATTERN,
    r#"\A(?:^\s*(>=|<=|==|!=|>|<)\s*(.+?)\s*$)"#
);

crate::native::patterns::compiled!(
    GITHUB_SHORTHAND_PATTERN,
    r#"^github\.com/[\w.-]+/[\w.-]+/?$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        default_field ["default"],
        distribution_owned || [],
        env_requires || [],
        required => true,
    }
    Job {
        id,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
}

crate::native::inputs::assign! {
    Out {
        set_default ["default"],
        set_required ["required"] => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_and_ownership() {
        assert!(check_requires(">=0.12", "v0.12.0-rc1+abc").is_ok());
        assert!(check_requires("!=1.0", "1").is_err());
        assert!(!owned("cron/runs.json", &[]));
        assert!(!owned("skills/a/.env", &[]));
        assert!(owned("skills/a/SKILL.md", &["skills/a".into()]));
        assert!(!owned("skills/ab/SKILL.md", &["skills/a".into()]));
    }
}
