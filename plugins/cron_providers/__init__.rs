//! Cron provider discovery. Only a caller-supplied factory can load a scheduler.
use crate::cron::scheduler_provider::CronScheduler;
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub fn builtin(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "" | "builtin" | "in-process" | "inprocess"
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDir {
    pub name: String,
    pub path: PathBuf,
    pub bundled: bool,
}

#[derive(Default)]
pub struct Choice {
    pub selected: String,
    pub enabled: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
}

impl Choice {
    fn allowed(&self, provider: &ProviderDir) -> bool {
        !builtin(&provider.name)
            && !self.disabled.contains(&provider.name)
            && (provider.bundled
                || self.selected.trim() == provider.name
                || self.enabled.contains(&provider.name))
    }
}

fn candidate(path: &Path, bundled: bool) -> bool {
    ["__init__.rs", "__init__.py"].iter().any(|name| {
        let init = path.join(name);
        if !init.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return false;
        }
        if bundled {
            return true;
        }
        let mut bytes = Vec::new();
        if fs::File::open(init)
            .and_then(|f| f.take(32772).read_to_end(&mut bytes))
            .is_err()
        {
            return false;
        }
        let src: String = String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .chars()
            .take(8192)
            .collect();
        src.contains("register_cron_scheduler") || src.contains("CronScheduler")
    })
}

pub fn provider_dirs(bundled_dir: &Path, user_plugins: Option<&Path>) -> Vec<ProviderDir> {
    let mut providers = vec![];
    let mut seen = BTreeSet::new();
    for (root, bundled) in [(Some(bundled_dir), true), (user_plugins, false)] {
        let Some(root) = root else { continue };
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with(['_', '.'])
                || seen.contains(&name)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || !entry.file_type().is_ok_and(|t| t.is_dir())
                || !candidate(&entry.path(), bundled)
            {
                continue;
            }
            seen.insert(name.clone());
            providers.push(ProviderDir {
                name,
                path: entry.path(),
                bundled,
            });
        }
    }
    providers
}

pub fn find_provider_dir(name: &str, bundled: &Path, user: Option<&Path>) -> Option<ProviderDir> {
    provider_dirs(bundled, user)
        .into_iter()
        .find(|p| p.name == name)
}

pub fn discover_cron_schedulers(
    bundled: &Path,
    user: Option<&Path>,
    choice: &Choice,
    mut metadata: impl FnMut(&ProviderDir) -> (String, bool),
) -> Vec<(String, String, bool)> {
    provider_dirs(bundled, user)
        .into_iter()
        .map(|p| {
            let (description, available) = metadata(&p);
            let active = choice.allowed(&p) && available;
            (p.name, description, active)
        })
        .collect()
}

pub fn load_cron_scheduler<S: CronScheduler>(
    name: &str,
    bundled: &Path,
    user: Option<&Path>,
    choice: &Choice,
    factory: impl FnOnce(&ProviderDir) -> Option<S>,
) -> Option<S> {
    if builtin(name) {
        return None;
    }
    let provider = find_provider_dir(name, bundled, user)?;
    if !choice.allowed(&provider) {
        return None;
    }
    factory(&provider)
}

crate::native::inputs::selectors! {
    @module membership;
    Source {
        cron_scheduler ["CronScheduler"],
        register_cron_scheduler ["register_cron_scheduler"],
    }
}
