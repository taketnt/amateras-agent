use crate::storage_space::{ensure_reserve, release_reserve_if_full};
use std::{
    collections::HashSet,
    io::{self, Read},
    path::{Path, PathBuf},
};
pub fn housekeeping_media_caches<E>(
    hours: u64,
    mut cleanup: impl FnMut(&str, Option<u64>) -> Result<usize, E>,
) -> Vec<(&'static str, Result<usize, E>)> {
    [
        "Image",
        "Document",
        "Audio",
        "Video",
        "Screenshot",
        "Spillover",
        "Terminal temp",
        "Bot DM",
        "Bot relay",
    ]
    .into_iter()
    .map(|name| (name, cleanup(name, (name != "Spillover").then_some(hours))))
    .collect()
}
pub fn housekeeping_scratch_prune(
    homes: &[PathBuf],
    mut prune: impl FnMut(&Path) -> bool,
) -> usize {
    let mut seen = HashSet::new();
    homes
        .iter()
        .filter(|home| seen.insert(*home))
        .map(|home| home.join("cache/scratch"))
        .filter(|p| p.is_dir() && !p.is_symlink() && prune(p))
        .count()
}
pub fn tend_reserve(
    home: &Path,
    configured_mb: Option<u64>,
    free: impl FnOnce(&Path) -> io::Result<u64>,
    random: &mut impl Read,
) -> io::Result<bool> {
    if release_reserve_if_full(home) {
        return Ok(true);
    }
    if let Some(mb) = configured_mb {
        ensure_reserve(home, mb, free, random)?
    }
    Ok(false)
}
