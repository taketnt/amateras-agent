//! Offline profile staging. The host supplies a private directory and an approved archive writer.
use super::{
    profiles_export_scrub,
    profiles_run_elsewhere::{profile_id, require_home_runs_here},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub const MANIFEST: &str = "manifest.json";
pub const FORMAT: u64 = 1;
pub const AGENT_ROOT_DBS: [&str; 3] = ["state.db", "memory_store.db", "verification_evidence.db"];
pub const MEDIA_ROOT_DIRS: [&str; 3] = ["images", "attachments", "media"];

pub struct LocalProfile {
    pub name: String,
    pub display_name: String,
    pub home: PathBuf,
}

impl LocalProfile {
    pub fn label(&self) -> &str {
        if self.display_name.is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }
}

pub fn run_id_for(request_key: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("default\0{request_key}").as_bytes())
    )[..32]
        .into()
}

pub fn valid_name(name: &str) -> Option<String> {
    let s = name.to_ascii_lowercase();
    (profile_id(&s)
        && !matches!(
            s.as_str(),
            "amateras" | "hermes" | "default" | "test" | "tmp" | "root" | "sudo"
        ))
    .then_some(s)
}

pub(crate) fn slug(text: &str) -> String {
    let mut result = String::new();
    let mut invalid = false;
    for ch in text.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            if invalid {
                result.push('-');
            }
            result.push(ch);
            invalid = false;
        } else {
            invalid = true;
        }
    }
    result.trim_matches(['-', '_']).chars().take(64).collect()
}

pub fn suggest_name(p: &LocalProfile, taken: &[String], hostname: &str) -> String {
    let names: BTreeSet<_> = taken.iter().map(|s| s.to_ascii_lowercase()).collect();
    if let Some(name) = valid_name(&p.name).filter(|n| !names.contains(n)) {
        return name;
    }
    let host = slug(hostname.split('.').next().unwrap_or(""));
    let host = if host.is_empty() { "computer" } else { &host };
    let base = if p.name == "default" {
        valid_name(&slug(&p.display_name)).or_else(|| valid_name(host))
    } else {
        valid_name(&slug(&format!("{}-{host}", p.name)))
    }
    .unwrap_or_else(|| "agent".into());
    if !names.contains(&base) {
        return base;
    }
    for n in 2_u64.. {
        let suffix = format!("-{n}");
        let name = format!("{}{suffix}", &base[..base.len().min(64 - suffix.len())]);
        if !names.contains(&name) {
            return name;
        }
    }
    unreachable!()
}

pub fn safe_member(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.contains(char::is_control)
        && path.split('/').all(|s| {
            let k = s.to_ascii_lowercase();
            !s.is_empty()
                && !s.ends_with(['.', ' '])
                && !s.starts_with('.')
                && !profiles_export_scrub::gateway_connection_store(s)
                && !k.starts_with("auth.")
                && !k.contains("credentials")
                && !k.contains("secret")
                && !k.contains("token")
                && !k.ends_with(".env")
                && !k.ends_with(".key")
                && !k.ends_with(".pem")
                && !matches!(
                    k.as_str(),
                    "id_rsa" | "id_ed25519" | "profiles_run_elsewhere" | "profiles" | "consents"
                )
                && ![".db-shm", ".db-wal", ".db-journal"]
                    .iter()
                    .any(|x| k.ends_with(*x))
        })
}

/// A consistent SQLite snapshot, including committed WAL entries, in trusted private staging.
pub fn backup_database(source: &Path, destination: &Path) -> Result<(), String> {
    if !source.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("unsafe database".into());
    }
    let db =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    drop(options.open(destination).map_err(|e| e.to_string())?);
    if let Err(e) = db.backup(rusqlite::DatabaseName::Main, destination, None) {
        let _ = fs::remove_file(destination);
        return Err(e.to_string());
    }
    Ok(())
}

/// The host must check opaque content (including SQLite and media) for secrets
/// and reject anything it cannot verify. It receives no auth store or dotenv.
pub trait PackHost {
    fn approve(&self, p: &LocalProfile) -> bool;
    fn redact(&self, text: &str) -> io::Result<String>;
    fn verify(&self, staged: &Path) -> Result<(), String>;
    fn publish_archive(
        &mut self,
        manifest: &Value,
        stage: &Path,
        output: &Path,
    ) -> Result<(), String>;
}

fn stage_profile(p: &LocalProfile, stage: &Path, host: &impl PackHost) -> Result<(), String> {
    require_home_runs_here(&p.home)?;
    if !host.approve(p) {
        return Err("transfer declined".into());
    }
    let source = p.home.canonicalize().map_err(|e| e.to_string())?;
    let work = stage
        .parent()
        .ok_or("invalid stage")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if work.starts_with(&source) {
        return Err("stage must be outside the source".into());
    }
    let copy = || -> io::Result<()> {
        fs::create_dir(stage)?;
        let mut stack = vec![String::new()];
        while let Some(parent) = stack.pop() {
            for item in fs::read_dir(p.home.join(&parent))? {
                let item = item?;
                let name = item
                    .file_name()
                    .into_string()
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                if parent.is_empty()
                    && !matches!(
                        name.as_str(),
                        "SOUL.md"
                            | "config.yaml"
                            | "skills"
                            | "memories"
                            | "sessions"
                            | "cron"
                            | "plans"
                            | "images"
                            | "media"
                            | "attachments"
                    )
                    && !AGENT_ROOT_DBS.contains(&name.as_str())
                {
                    continue;
                }
                let rel = if parent.is_empty() {
                    name
                } else {
                    format!("{parent}/{name}")
                };
                if !safe_member(&rel) || (parent == "cron" && rel != "cron/jobs.json") {
                    continue;
                }
                let dest = stage.join(&rel);
                let kind = item.file_type()?;
                if kind.is_dir() {
                    fs::create_dir(dest)?;
                    stack.push(rel);
                } else if !kind.is_file() {
                    return Err(io::Error::other("link or special file in profile"));
                } else if rel.ends_with(".db") {
                    backup_database(&item.path(), &dest).map_err(io::Error::other)?;
                } else {
                    fs::copy(item.path(), dest)?;
                }
            }
        }
        profiles_export_scrub::scrub_export_secrets(stage, |s, _| host.redact(s))
    };
    copy().map_err(|e| e.to_string())?;
    host.verify(stage)
}

pub fn pack_profiles(
    names: &[String],
    known: &[LocalProfile],
    stage: &Path,
    output: &Path,
    host: &mut impl PackHost,
) -> Result<Value, String> {
    if names.is_empty()
        || !stage.symlink_metadata().is_ok_and(|m| m.is_dir())
        || fs::read_dir(stage)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err("empty selection or invalid staging area".into());
    }
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for name in names {
        if !seen.insert(name) {
            continue;
        }
        let p = known
            .iter()
            .find(|p| &p.name == name && profile_id(name))
            .ok_or("unknown profile")?;
        stage_profile(p, &stage.join(name), host)?;
        rows.push(
            json!({"root":name,"display_name":p.display_name,"sign_ins":[],"homes":[p.home]}),
        );
    }
    let manifest = json!({"format":FORMAT,"profiles":rows});
    host.publish_archive(&manifest, stage, output)?;
    Ok(manifest)
}

pub const NAME_MAX: usize = 64;

crate::native::inputs::required! {
    Manifest {
        profiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disambiguates_names_and_excludes_private_paths() {
        let p = LocalProfile {
            name: "default".into(),
            display_name: "My Agent".into(),
            home: PathBuf::new(),
        };
        assert_eq!(suggest_name(&p, &["MY-AGENT".into()], "host"), "my-agent-2");
        for name in [
            "../x",
            "auth.json",
            "a/.env",
            "profiles/x",
            "a/gateway-connections.json",
        ] {
            assert!(!safe_member(name));
        }
        assert_eq!(run_id_for("a").len(), 32);
    }
}
