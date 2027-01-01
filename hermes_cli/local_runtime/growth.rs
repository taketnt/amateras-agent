use super::{
    context_policy::{growth_decision, Estimator, HardwareBudget, ModelProfile},
    endpoint::Endpoint,
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

pub fn window_overrides_path(root: &Path) -> PathBuf {
    root.join("window_overrides.json")
}
pub fn load_window_overrides(root: &Path) -> BTreeMap<String, u64> {
    let read = || {
        let path = window_overrides_path(root);
        if !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let text = fs::read_to_string(path).ok()?;
        let values =
            serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()?;
        values
            .as_object()?
            .iter()
            .map(|(k, v)| {
                let n = v
                    .as_u64()
                    .or_else(|| v.as_str()?.trim().parse().ok())
                    .or_else(|| {
                        v.as_f64()
                            .filter(|x| *x >= 0. && *x < u64::MAX as f64)
                            .map(|x| x as u64)
                    })?;
                Some((k.clone(), n))
            })
            .collect::<Option<BTreeMap<_, _>>>()
    };
    read().unwrap_or_default()
}
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn update(root: &Path, id: &str, window: Option<u64>) -> io::Result<()> {
    use std::io::Write;
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("Window state unavailable"))?;
    let mut values = load_window_overrides(root);
    if let Some(w) = window {
        values.insert(id.to_owned(), w);
    } else if values.remove(id).is_none() {
        return Ok(());
    }
    fs::create_dir_all(root)?;
    let path = window_overrides_path(root);
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&temp)?;
    let result = (|| {
        let data = serde_json::to_vec_pretty(&values).map_err(io::Error::other)?;
        out.write_all(&data)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
pub fn save_window_override(root: &Path, id: &str, window: u64) -> io::Result<()> {
    update(root, id, Some(window))
}
pub fn clear_window_override(root: &Path, id: &str) -> io::Result<()> {
    update(root, id, None)
}
pub fn is_managed_endpoint(base_url: &str, state: Option<&Endpoint>) -> bool {
    state.is_some_and(|ep| {
        ep.process.is_some()
            && !base_url.is_empty()
            && base_url.trim_end_matches('/') == ep.base_url.trim_end_matches('/')
    })
}
pub trait GrowthHost: Estimator {
    fn managed_endpoint(&self) -> Option<Endpoint>;
    fn runtimes_root(&self) -> &Path;
    /// Read a staged GGUF and apply catalog and as-loaded corrections.
    fn loaded_profile(&self, model: &str) -> Option<(ModelProfile, HardwareBudget)>;
    fn idle(&self, model: &str) -> bool;
    fn drafting(&self, model: &str) -> bool;
    fn resident_bytes(&self, model: &str, current: u64, drafting: bool) -> Option<u64>;
    /// Price the requested preset against live GPU headroom after reclaiming the current allocation.
    fn live_window(
        &self,
        model: &str,
        budget: HardwareBudget,
        own_bytes: u64,
        requested: u64,
    ) -> Option<u64>;
    fn approve_growth(&mut self, model: &str, requested: u64) -> bool;
    fn refresh(&mut self, expected: &Endpoint) -> bool;
    fn materialized_window(&self, model: &str) -> Option<u64>;
}
pub fn maybe_grow_window(
    host: &mut impl GrowthHost,
    model: &str,
    base_url: &str,
    tokens: u64,
    current: u64,
    speed: Option<f64>,
) -> Option<u64> {
    let ep = host.managed_endpoint()?;
    if !is_managed_endpoint(base_url, Some(&ep)) {
        return None;
    }
    let (p, b) = host.loaded_profile(model)?;
    let next = growth_decision(
        host,
        &p,
        b,
        current,
        tokens,
        speed,
        host.idle(model),
        true,
        true,
    )
    .next_window?;
    let own = host
        .resident_bytes(model, current, host.drafting(model))
        .unwrap_or(0);
    if host.live_window(model, b, own, next)? < next
        || !host.approve_growth(model, next)
        || host.managed_endpoint()? != ep
        || !host.idle(model)
    {
        return None;
    }
    save_window_override(host.runtimes_root(), model, next).ok()?;
    if !host.refresh(&ep) {
        return None;
    }
    host.materialized_window(model).filter(|&n| n >= next)
}
crate::native::inputs::fields! {
    @module result_inputs;
    State {
        base_url => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn override_round_trip() {
        let root = std::env::temp_dir().join(format!(
            "amateras-growth-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        save_window_override(&root, "a", 65536).unwrap();
        save_window_override(&root, "b", 8192).unwrap();
        clear_window_override(&root, "a").unwrap();
        assert_eq!(
            load_window_overrides(&root),
            BTreeMap::from([("b".into(), 8192)])
        );
        fs::remove_file(window_overrides_path(&root)).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
