//! Build provenance for both editions. Read only a stamp adjacent to the running binary.
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    pub base_version: String,
    pub derived_version: String,
    pub distance: Option<u64>,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub source: String,
    pub dirty: bool,
    pub commit_date: Option<i64>,
    pub distribution: Option<String>,
}

pub fn derived_version(
    base: &str,
    distance: Option<u64>,
    dirty: bool,
    short: Option<&str>,
) -> String {
    match distance {
        Some(n) if n > 0 => match short.filter(|s| !s.is_empty()) {
            Some(sha) => format!("{base}+{n}.g{sha}{}", if dirty { ".dirty" } else { "" }),
            None => format!("{base}+{n}"),
        },
        None if dirty => format!("{base}+?"),
        _ => base.to_owned(),
    }
}

impl VersionInfo {
    pub fn display_version(&self) -> String {
        if self.base_version == "unknown" {
            self.derived_version.clone()
        } else {
            derived_version(&self.base_version, self.distance, false, None)
        }
    }

    pub fn code_identity(&self) -> Value {
        json!({"sha":self.commit, "short_sha":self.commit.as_deref().and_then(|s| s.get(..8)),
            "version":self.base_version,"source":self.source,"commit_date":self.commit_date})
    }

    fn fallback() -> Self {
        Self {
            base_version: env!("CARGO_PKG_VERSION").into(),
            derived_version: env!("CARGO_PKG_VERSION").into(),
            distance: None,
            commit: None,
            branch: None,
            source: "fallback".into(),
            dirty: false,
            commit_date: None,
            distribution: None,
        }
    }
}

fn printable(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_graphic())
}

pub fn stamp_version_info(doc: &Value, checkout_sha: Option<&str>) -> Option<VersionInfo> {
    let commit = doc["commit"].as_str()?;
    if !matches!(commit.len(), 40 | 64)
        || !commit.bytes().all(|c| c.is_ascii_hexdigit())
        || commit.bytes().all(|c| c == b'0')
        || doc["payload"] == "light"
        || !matches!(
            doc["updateMechanism"].as_str()?,
            "self" | "app-installer" | "electron-updater" | "external" | "microsoft-store"
        )
    {
        return None;
    }
    let source = match doc["source"].as_str() {
        Some(s @ ("commit-build" | "ci" | "docker" | "fallback" | "git" | "local" | "nix")) => s,
        _ => "build",
    };
    if source == "git" && checkout_sha.is_some_and(|sha| sha != commit) {
        return None;
    }
    let base = doc["baseVersion"]
        .as_str()
        .filter(|v| printable(v))
        .unwrap_or("unknown");
    let display = doc["displayVersion"]
        .as_str()
        .filter(|v| printable(v))
        .unwrap_or(base);
    let distance = doc["distance"]
        .as_u64()
        .or_else(|| doc["distance"].as_str()?.trim().parse().ok());
    let distribution = doc["distribution"]
        .as_str()
        .filter(|v| matches!(*v, "docker" | "desktop-app" | "nix"))
        .map(str::to_owned);
    Some(VersionInfo {
        base_version: base.into(),
        derived_version: display.into(),
        distance,
        commit: Some(commit.into()),
        branch: doc["branch"]
            .as_str()
            .filter(|s| printable(s))
            .map(str::to_owned),
        source: source.into(),
        dirty: doc["dirty"].as_bool().unwrap_or(false),
        commit_date: doc["commitDate"].as_i64(),
        distribution,
    })
}

fn read_stamp(dir: &Path) -> Option<VersionInfo> {
    let path = dir.join("install-stamp.json");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    stamp_version_info(&doc, None)
}

fn resolve() -> VersionInfo {
    std::env::current_exe()
        .ok()
        .and_then(|p| read_stamp(p.parent()?))
        .unwrap_or_else(VersionInfo::fallback)
}

static INFO: Mutex<Option<VersionInfo>> = Mutex::new(None);

pub fn get_version_info(refresh: bool) -> VersionInfo {
    let mut state = INFO.lock().unwrap_or_else(|p| p.into_inner());
    if refresh {
        *state = None;
    }
    state.get_or_insert_with(resolve).clone()
}

pub fn installed_commit_sha() -> Option<String> {
    resolve().commit
}

pub fn amateras_user_agent(product: &str) -> String {
    format!("{product}/{}", get_version_info(false).base_version)
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    VersionInfo {
        base_version,
        derived_version,
        distance,
        commit,
        branch,
        source,
        dirty => false,
        commit_date => null,
        distribution => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        base_version ["baseVersion"] || "unknown",
        branch || null,
        commit || null,
        commit_date ["commitDate"],
        dirty,
        display_version ["displayVersion"],
        distance,
        distribution,
        payload,
        source || "",
        update_mechanism ["updateMechanism"],
    }
}

pub const MAX_NEWER_RELEASE_CHECKS: usize = 3;

crate::native::inputs::selectors! {
    @module membership;
    Data {
        commit ["commit"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Project {
        version,
    }
}

crate::native::inputs::checks! {
    Data {
        payload_is_light ["payload"] eq => "light",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_distinguishes_build_and_display() {
        let doc = json!({"baseVersion":"1.2.3","displayVersion":"1.2.3+4.g12345678",
            "distance":"4","commit":"12345678".repeat(5),"updateMechanism":"external",
            "distribution":"docker","source":"ci","dirty":true});
        let info = stamp_version_info(&doc, None).unwrap();
        assert_eq!(info.display_version(), "1.2.3+4");
        assert_eq!(info.code_identity()["short_sha"], "12345678");
        assert_eq!(
            derived_version("1.2.3", Some(4), true, Some("12345678")),
            "1.2.3+4.g12345678.dirty"
        );
    }

    #[test]
    fn placeholders_and_moved_checkouts_are_ignored() {
        let mut doc = json!({"source":"git","commit":"0".repeat(40),"updateMechanism":"self"});
        assert!(stamp_version_info(&doc, None).is_none());
        doc["commit"] = json!("1".repeat(40));
        assert!(stamp_version_info(&doc, Some(&"2".repeat(40))).is_none());
        doc["payload"] = json!("light");
        assert!(stamp_version_info(&doc, None).is_none());
    }
}
