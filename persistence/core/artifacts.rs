//! Local transcript paths and best-effort removal for a batch of sessions.
use super::identity::SessionId;
use std::{collections::BTreeSet, fs, path::PathBuf};

pub const TRANSCRIPT_SUFFIXES: [&str; 2] = [".json", ".jsonl"];
pub const REQUEST_DUMP_PATTERN: &str = "request_dump_{session_id}_*.json";
fn is_dump_of(name: &str, ids: &BTreeSet<&str>) -> bool {
    let Some(body) = name
        .strip_prefix("request_dump_")
        .and_then(|s| s.strip_suffix(".json"))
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
    fn paths(&self, ids: BTreeSet<&str>) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if ids.is_empty() {
            return paths;
        }
        for id in &ids {
            for suffix in TRANSCRIPT_SUFFIXES {
                paths.push(self.transcript_dir.join(format!("{id}{suffix}")))
            }
            paths.push(self.transcript_dir.join(format!("session_{id}.json")))
        }
        let offset = paths.len();
        if let Ok(entries) = fs::read_dir(&self.transcript_dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|s| is_dump_of(s, &ids))
                {
                    paths.push(entry.path())
                }
            }
        }
        paths[offset..].sort();
        paths
    }
    pub fn paths_for(&self, id: &SessionId) -> Vec<PathBuf> {
        self.paths(valid_ids(std::iter::once(id)))
    }
    pub fn remove_for<'a>(&self, ids: impl IntoIterator<Item = &'a SessionId>) {
        for path in self.paths(valid_ids(ids)) {
            let _ = fs::remove_file(path);
        }
    }
}
// IDs are untrusted when importing transcripts. Never interpret them as paths.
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
