//! Skip repeat empty reads only while every observed file remains unchanged.
use super::files::{file_signature, mtime_is_racy, FileSignature};
use std::{
    collections::HashMap,
    hash::Hash,
    path::Path,
    time::{Duration, Instant},
};

pub const RECHECK_SECONDS: f64 = 60.0;
type Signature = Vec<Option<FileSignature>>;

pub struct UnchangedEmpty<K> {
    seen: HashMap<K, (Signature, Instant)>,
}
impl<K> Default for UnchangedEmpty<K> {
    fn default() -> Self {
        Self {
            seen: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> UnchangedEmpty<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The snapshot precedes the read. A concurrent change invalidates this
    /// entry on the next poll. Only a completed empty read can enter the cache.
    pub fn has_work<P: AsRef<Path>, E>(
        &mut self,
        key: K,
        files: impl IntoIterator<Item = P>,
        read: impl FnOnce() -> Result<bool, E>,
    ) -> Result<bool, E> {
        let signature: Signature = files
            .into_iter()
            .map(|p| p.as_ref().metadata().ok().map(|m| file_signature(&m)))
            .collect();
        let settled = signature.first().is_some_and(Option::is_some)
            && !signature.iter().flatten().any(|sig| mtime_is_racy(sig.0));
        if self.seen.get(&key).is_some_and(|(prev, time)| {
            prev == &signature && time.elapsed() < Duration::from_secs_f64(RECHECK_SECONDS)
        }) {
            return Ok(false);
        }
        self.seen.remove(&key);
        if read()? {
            return Ok(true);
        }
        if settled && !cfg!(windows) {
            self.seen.insert(key, (signature, Instant::now()));
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    #[test]
    fn no_cache_after_work_error_or_missing_primary() {
        let mut cache = UnchangedEmpty::new();
        let none: [&Path; 0] = [];
        assert!(!cache.has_work("k", none, || Ok::<_, ()>(false)).unwrap());
        assert!(cache.has_work("k", none, || Ok::<_, ()>(true)).unwrap());
        assert!(cache.has_work("k", none, || Err(1)).is_err());
        assert!(cache.seen.is_empty());
    }
    #[test]
    fn primary_and_optional_sidecar_are_both_tracked() -> io::Result<()> {
        use std::fs;
        use std::time::SystemTime;
        let (file, path) = super::super::files::mkstemp_beside(
            &std::env::temp_dir().join("x"),
            "aa-cache-",
            ".tmp",
        )?;
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(86400))?;
        drop(file);
        let side = path.with_extension("side");
        let files = [&path, &side];
        let mut cache = UnchangedEmpty::new();
        let empty = || Ok::<_, io::Error>(false);
        assert!(!cache.has_work("k", files, empty)?);
        if !cfg!(windows) {
            assert!(!cache.has_work("k", files, || Ok::<_, io::Error>(true))?);
            cache.seen.get_mut("k").unwrap().1 -= Duration::from_secs(61);
            assert!(cache.has_work("k", files, || Ok::<_, io::Error>(true))?);
            assert!(!cache.has_work("k", files, empty)?);
        }
        fs::File::create_new(&side)?;
        assert!(cache.has_work("k", files, || Ok::<_, io::Error>(true))?);
        fs::remove_file(path)?;
        fs::remove_file(side)?;
        Ok(())
    }
}
