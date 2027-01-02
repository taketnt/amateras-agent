//! Local transcript paths and best-effort removal for a batch of sessions.
use super::identity::SessionId;
use std::{collections::BTreeSet, fs, path::PathBuf};

pub const TRANSCRIPT_SUFFIXES: [&str; 2] = [".json", ".jsonl"];
pub const REQUEST_DUMP_PATTERN: &str = "request_dump_{session_id}_*.json";
const DUMP_PREFIX: &str = "request_dump_";
const DUMP_SUFFIX: &str = ".json";

/// True when `REQUEST_DUMP_PATTERN` matches *name* for an id in *ids*, literally.
fn is_dump_of(name: &str, ids: &BTreeSet<&str>) -> bool {
    let Some(body) = name
        .strip_prefix(DUMP_PREFIX)
        .and_then(|s| s.strip_suffix(DUMP_SUFFIX))
    else {
        return false;
    };
    body.match_indices('_')
        .any(|(i, _)| ids.contains(&body[..i]))
}
pub struct SessionArtifacts {
    pub transcript_dir: PathBuf,
}
impl SessionArtifacts {
    fn fixed_paths(&self, sid: &str) -> Vec<PathBuf> {
        let mut paths: Vec<_> = TRANSCRIPT_SUFFIXES
            .iter()
            .map(|suffix| self.transcript_dir.join(format!("{sid}{suffix}")))
            .collect();
        paths.push(self.transcript_dir.join(format!("session_{sid}.json")));
        paths
    }
    /// Existing request dumps of any id in *ids*, from one directory listing.
    fn request_dumps(&self, ids: &BTreeSet<&str>) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.transcript_dir) else {
            return Vec::new();
        };
        let mut dumps: Vec<_> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|s| is_dump_of(s, ids))
            })
            .map(|entry| self.transcript_dir.join(entry.file_name()))
            .collect();
        dumps.sort();
        dumps
    }
    /// Existing request dumps plus the three transcript and snapshot paths whether or not they exist.
    pub fn paths_for(&self, id: &SessionId) -> Vec<PathBuf> {
        let ids = valid_ids(std::iter::once(id));
        let mut paths: Vec<_> = ids.iter().flat_map(|sid| self.fixed_paths(sid)).collect();
        paths.extend(self.request_dumps(&ids));
        paths
    }
    /// Unlink every artifact of every id, best-effort: missing files and errors are ignored.
    pub fn remove_for<'a>(&self, ids: impl IntoIterator<Item = &'a SessionId>) {
        let ids = valid_ids(ids);
        if ids.is_empty() {
            return;
        }
        let fixed = ids.iter().flat_map(|sid| self.fixed_paths(sid));
        for path in fixed
            .collect::<Vec<_>>()
            .into_iter()
            .chain(self.request_dumps(&ids))
        {
            let _ = fs::remove_file(path);
        }
    }
}
// Safer than upstream: IDs are untrusted when importing transcripts. Never interpret them as paths.
fn valid_ids<'a>(ids: impl IntoIterator<Item = &'a SessionId>) -> BTreeSet<&'a str> {
    ids.into_iter()
        .map(|id| id.0.as_str())
        .filter(|s| {
            !s.is_empty()
                && !s.contains(['/', '\\', '\0'])
                && !std::path::Path::new(s).has_root()
                && matches!(
                    std::path::Path::new(s).components().next(),
                    Some(std::path::Component::Normal(_))
                )
        })
        .collect()
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionArtifacts {
        transcript_dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remove_exact_sessions_only() {
        let dir = std::env::temp_dir().join(format!("amateras-artifacts-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let files = SessionArtifacts {
            transcript_dir: dir.clone(),
        };
        let sid = SessionId::from("a_b");
        let names = [
            "a_b.json",
            "a_b.jsonl",
            "session_a_b.json",
            "request_dump_a_b_z.json",
            "request_dump_a_b_.json",
            "request_dump_a_bc_z.json",
            "a_b.txt",
        ];
        for n in names {
            fs::write(dir.join(n), "").unwrap()
        }
        let paths = files.paths_for(&sid);
        assert_eq!(paths.len(), 5);
        assert_eq!(paths[3], dir.join(names[4]));
        assert!(files.paths_for(&SessionId::from("../outside")).is_empty());
        files.remove_for([&sid, &sid]);
        files.remove_for([&sid]);
        for (i, n) in names.iter().enumerate() {
            assert_eq!(dir.join(n).exists(), i >= 5)
        }
        fs::remove_dir_all(dir).unwrap()
    }
}
