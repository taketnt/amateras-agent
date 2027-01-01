//! Bounded, process-wide directory listing cache for checkpoint preflight.
use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

const SETTLE: Duration = Duration::from_secs(2);
const FULL_READ: Duration = Duration::from_secs(300);
const MAX_ROOTS: usize = 8;
const MAX_PATHS: usize = 20_000;

#[derive(Clone, PartialEq)]
struct Stamp {
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}
impl Stamp {
    fn read(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path)?;
        Ok(Self {
            modified: m.modified()?,
            #[cfg(unix)]
            identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        })
    }
    fn settled(&self, cutoff: SystemTime) -> bool {
        #[cfg(unix)]
        {
            let (_, _, s, ns) = self.identity;
            if s >= 0
                && SystemTime::UNIX_EPOCH
                    .checked_add(Duration::new(s as u64, ns as u32))
                    .is_none_or(|t| t >= cutoff)
            {
                return false;
            }
        }
        self.modified < cutoff
    }
}

struct Listing {
    stamp: Option<Stamp>,
    files: usize,
    subdirs: Option<Vec<PathBuf>>,
}

#[derive(PartialEq)]
struct Key(PathBuf, Vec<String>, usize);
struct Root {
    key: Key,
    first: Instant,
    listings: HashMap<PathBuf, Arc<Listing>>,
}
static ROOTS: LazyLock<Mutex<VecDeque<Arc<Root>>>> = LazyLock::new(Mutex::default);

// Case-sensitive basename globs with shell character classes. Remember the
// last star instead of recursively backtracking through every star.
fn atom(pattern: &[char], c: char) -> Option<usize> {
    match pattern.first()? {
        '?' => Some(1),
        '[' => {
            let negate = pattern.get(1) == Some(&'!');
            let mut i = 1 + usize::from(negate);
            let start = i + usize::from(pattern.get(i) == Some(&']'));
            let Some(end) = pattern
                .get(start..)
                .and_then(|s| s.iter().position(|&v| v == ']'))
                .map(|n| n + start)
            else {
                return (c == '[').then_some(1);
            };
            let mut found = false;
            while i < end {
                if i + 2 < end && pattern[i + 1] == '-' {
                    found |= (pattern[i]..=pattern[i + 2]).contains(&c);
                    i += 3;
                } else {
                    found |= pattern[i] == c;
                    i += 1;
                }
            }
            (negate != found).then_some(end + 1)
        }
        &literal => (literal == c).then_some(1),
    }
}

fn matches(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        if pattern.get(p) == Some(&'*') {
            p += 1;
            star = Some((p, n));
        } else if let Some(width) = atom(&pattern[p..], name[n]) {
            p += width;
            n += 1;
        } else if let Some((resume, consumed)) = star {
            n = consumed + 1;
            p = resume;
            star = Some((p, n));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

fn read(
    path: &Path,
    stamp: Stamp,
    patterns: &[(Vec<char>, bool)],
    room: usize,
) -> io::Result<Listing> {
    let mut listing = Listing {
        stamp: Some(stamp),
        files: 0,
        subdirs: Some(Vec::new()),
    };
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name: Vec<_> = entry.file_name().to_string_lossy().chars().collect();
        let excluded = |dir| patterns.iter().any(|(p, d)| *d == dir && matches(p, &name));
        if excluded(false) {
            continue;
        }
        let directory = match entry.file_type() {
            Ok(kind) => kind.is_dir(),
            Err(_) => {
                listing.stamp = None;
                false
            }
        };
        if directory {
            if !excluded(true) {
                listing.subdirs.as_mut().unwrap().push(entry.path());
            }
        } else {
            listing.files += 1;
            if listing.files > room {
                listing.subdirs = None;
                break;
            }
        }
    }
    Ok(listing)
}

/// Count candidates up to limit + 1. Request a fresh walk before refusing
/// a snapshot, since some filesystems do not update directory timestamps.
pub fn count_candidates(root: &Path, excludes: &[&str], limit: usize, fresh: bool) -> usize {
    let key = Key(
        root.to_owned(),
        excludes.iter().map(|s| s.to_string()).collect(),
        limit,
    );
    let now = Instant::now();
    let known = ROOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|r| !fresh && r.key == key && now.saturating_duration_since(r.first) <= FULL_READ)
        .cloned();
    let mut current = Root {
        key,
        first: known.as_ref().map_or(now, |r| r.first),
        listings: HashMap::new(),
    };
    let patterns: Vec<_> = excludes
        .iter()
        .map(|s| {
            (
                s.strip_suffix('/').unwrap_or(s).chars().collect::<Vec<_>>(),
                s.ends_with('/'),
            )
        })
        .collect();
    let cutoff = SystemTime::now() - SETTLE;
    let mut pending = vec![root.to_owned()];
    let mut count = 0usize;
    let mut paths = 0;
    while let Some(path) = pending.pop() {
        let Ok(stamp) = Stamp::read(&path) else {
            continue;
        };
        let cached = known
            .as_ref()
            .and_then(|r| r.listings.get(&path))
            .filter(|entry| {
                entry.stamp.as_ref() == Some(&stamp)
                    && (entry.subdirs.is_some() || entry.files > limit - count)
            });
        let listing = if let Some(cached) = cached {
            Arc::clone(cached)
        } else {
            let Ok(entry) = read(&path, stamp, &patterns, limit - count) else {
                continue;
            };
            Arc::new(entry)
        };
        let dirs = listing.subdirs.as_deref().unwrap_or_default();
        let size = dirs.len() + 1;
        if paths + size <= MAX_PATHS && listing.stamp.as_ref().is_some_and(|s| s.settled(cutoff)) {
            current.listings.insert(path, Arc::clone(&listing));
            paths += size;
        }
        count = count.saturating_add(listing.files);
        if count > limit {
            break;
        }
        pending.extend(dirs.iter().cloned());
    }
    let mut cache = ROOTS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|r| r.key != current.key);
    cache.push_back(Arc::new(current));
    if cache.len() > MAX_ROOTS {
        cache.pop_front();
    }
    count.min(limit.saturating_add(1))
}

pub const FULL_READ_EVERY_S: f64 = 300.0;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};

    #[test]
    fn bounds_and_directory_only_exclusions() {
        let root =
            std::env::temp_dir().join(format!("aa-count-{:x}", RandomState::new().hash_one(1)));
        fs::create_dir(&root).unwrap();
        for dir in ["keep", "build", "ignored"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        for file in [
            "a",
            "keep/build",
            "keep/b",
            "build/drop",
            "ignored/drop",
            "x.tmp",
            "a9",
        ] {
            fs::write(root.join(file), "").unwrap();
        }
        let excludes = ["build/", "ignored", "*.tmp", "a[0-9]"];
        assert_eq!(count_candidates(&root, &excludes, 1, false), 2);
        assert_eq!(count_candidates(&root, &excludes, 10, false), 3);
        fs::remove_file(root.join("keep/b")).unwrap();
        assert_eq!(count_candidates(&root, &excludes, 10, true), 2);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
            assert_eq!(count_candidates(&root, &excludes, 10, true), 3);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn glob_classes_and_splices() {
        let check = |pattern: &str, name: &str| {
            matches(
                &pattern.chars().collect::<Vec<_>>(),
                &name.chars().collect::<Vec<_>>(),
            )
        };
        assert!(check("a*[!0-9]?", "a-long-b7"));
        assert!(!check("*[a-z]", "HELLO"));
        assert!(check("[[]a", "[a"));
        assert!(check("[]]", "]"));
    }
}
