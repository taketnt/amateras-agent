//! Companion selection for a user-provided GGUF, without deleting companion files.
use super::{
    bootstrap::staged_in,
    gguf::{model_id_from_stem, read_gguf_header},
    hf_browse::split_suffix,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
pub const SIDELOAD_ASSETS_FILE: &str = "sideload_assets.json";
pub const KINDS: [&str; 2] = ["mmproj", "mtp_head"];
pub type Companions = BTreeMap<String, PathBuf>;
fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
}
pub fn companion_kind(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if !n.ends_with(".gguf") {
        return None;
    }
    if n.split(['-', '_', '.']).any(|s| s == "mmproj") {
        Some("mmproj")
    } else if n
        .strip_prefix("mtp")
        .is_some_and(|s| s.starts_with(['-', '_', '.']))
    {
        Some("mtp_head")
    } else {
        None
    }
}
fn quant(s: &str) -> bool {
    matches!(s, "bf16" | "fp16" | "f16" | "f32" | "fp32")
        || s.strip_prefix("iq")
            .or_else(|| s.strip_prefix('q'))
            .is_some_and(|r| {
                r.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
}
pub fn name_base(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    let stem = n.strip_suffix(".gguf").unwrap_or(&n);
    let stem = split_suffix(stem).map_or(stem, |(s, _)| s);
    let mut base = String::new();
    let mut rest = stem;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(['-', '_', '.']);
        let candidate = rest
            .strip_prefix("ud-")
            .or_else(|| rest.strip_prefix("ud_"))
            .unwrap_or(rest);
        let q = candidate.split(['-', '.']).next().unwrap_or("");
        if quant(q) {
            rest = &candidate[q.len()..];
            continue;
        }
        let first = candidate.split(['-', '.', '_']).next().unwrap_or("");
        if quant(first) {
            rest = &candidate[first.len()..];
            continue;
        }
        let token = rest.split(['-', '_', '.']).next().unwrap_or("");
        if !matches!(token, "mmproj" | "mtp") {
            base.extend(token.chars().filter(char::is_ascii_alphanumeric));
        }
        rest = &rest[token.len()..];
    }
    if base == "model" && companion_kind(name).is_some() {
        String::new()
    } else {
        base
    }
}
pub fn is_companion_file(file: &str, siblings: &[PathBuf]) -> bool {
    let Some(kind) = companion_kind(file) else {
        return false;
    };
    let base = name_base(file);
    kind == "mmproj"
        || base.is_empty()
        || siblings
            .iter()
            .any(|p| companion_kind(name(p)).is_none() && name_base(name(p)) == base)
}
fn rank(p: &Path) -> (usize, String) {
    let n = name(p).to_ascii_lowercase();
    let order = ["f16", "bf16", "f32", "q8"]
        .iter()
        .position(|s| n.split(['-', '_', '.']).any(|v| v.starts_with(*s)))
        .unwrap_or(4);
    (order, n)
}
pub fn embedding_width(p: &Path, kind: Option<&str>) -> Option<u64> {
    let h = read_gguf_header(p).ok()?;
    if kind == Some("mmproj") {
        ["clip.vision.projection_dim", "clip.audio.projection_dim"]
            .iter()
            .find_map(|k| h.metadata.get(*k)?.as_u64().filter(|v| *v > 0))
    } else {
        Some(h.n_embd()).filter(|v| *v > 0)
    }
}
pub fn fits_model(companion: &Path, kind: &str, model: &Path) -> bool {
    embedding_width(companion, Some(kind))
        .zip(embedding_width(model, None))
        .is_none_or(|(a, b)| a == b)
}
pub fn find_colocated(model: &Path, kind: &str, assets: &Path) -> Option<PathBuf> {
    let base = name_base(name(model));
    let mut folders = vec![model.parent()?.to_owned()];
    if model.is_symlink() {
        if let Some(p) = model
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned))
        {
            folders.push(p);
        }
    }
    folders.push(assets.to_owned());
    let mut seen = BTreeSet::new();
    for folder in folders {
        if !seen.insert(folder.clone()) {
            continue;
        }
        let Ok(dir) = fs::read_dir(&folder) else {
            continue;
        };
        let files: Vec<_> = dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| name(p).to_ascii_lowercase().ends_with(".gguf") && p.is_file())
            .collect();
        let mut candidates: Vec<_> = files
            .iter()
            .filter(|p| {
                companion_kind(name(p)) == Some(kind)
                    && is_companion_file(name(p), &files)
                    && fits_model(p, kind, model)
            })
            .collect();
        candidates.sort_by_key(|p| rank(p));
        if !base.is_empty() {
            if let Some(p) = candidates.iter().find(|p| name_base(name(p)) == base) {
                return Some(p.to_path_buf());
            }
        }
        if folder != assets && staged_in(&folder, false).len() == 1 {
            if let Some(p) = candidates.iter().find(|p| name_base(name(p)).is_empty()) {
                return Some(p.to_path_buf());
            }
        }
    }
    None
}
pub fn pick_repo_companions(paths: &[String], model_path: &str) -> BTreeMap<String, String> {
    let model = Path::new(model_path);
    let base = name_base(name(model));
    let paths: Vec<&Path> = paths
        .iter()
        .filter(|s| super::hf_browse::safe_relative(s))
        .map(Path::new)
        .collect();
    let models: BTreeSet<_> = paths
        .iter()
        .map(|p| name(p))
        .filter(|s| s.to_ascii_lowercase().ends_with(".gguf") && companion_kind(s).is_none())
        .map(name_base)
        .collect();
    let mut out = BTreeMap::new();
    for kind in KINDS {
        let best = paths
            .iter()
            .copied()
            .filter(|p| companion_kind(name(p)) == Some(kind))
            .filter_map(|p| {
                let candidate = name_base(name(p));
                let named = !base.is_empty() && candidate == base;
                (named || candidate.is_empty() && models.len() == 1)
                    .then(|| ((!named, p.parent() != model.parent(), rank(p)), p))
            })
            .min_by_key(|(k, _)| k.clone());
        if let Some((_, p)) = best {
            out.insert(kind.into(), p.to_string_lossy().into_owned());
        }
    }
    out
}
static LOCK: Mutex<()> = Mutex::new(());
pub(super) fn atomic_text(path: &Path, text: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?;
    if parent.is_symlink() || path.is_symlink() {
        return Err(io::Error::other("linked output refused"));
    }
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".{}_{}.tmp", name(path), std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
pub struct Sideload<'a> {
    pub root: &'a Path,
    pub assets: &'a Path,
    pub user_home: &'a Path,
}
impl Sideload<'_> {
    pub fn sideload_assets_path(&self) -> PathBuf {
        self.root.join(SIDELOAD_ASSETS_FILE)
    }
    fn raw(&self) -> io::Result<Value> {
        let path = self.sideload_assets_path();
        if path.is_symlink() {
            return Err(io::Error::other("linked declarations refused"));
        }
        let raw = match fs::read_to_string(path) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!({})),
            Err(e) => return Err(e),
        };
        serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| io::Error::other("invalid companion declarations"))
    }
    fn path(&self, s: &str) -> Option<PathBuf> {
        if s.is_empty() || s.chars().any(char::is_control) {
            return None;
        }
        let p = Path::new(s);
        if p.components().any(|c| c == Component::ParentDir) {
            return None;
        }
        if let Ok(rest) = p.strip_prefix("~") {
            return Some(self.user_home.join(rest));
        }
        if s.starts_with('~') {
            return None;
        }
        Some(self.assets.join(p))
    }
    pub fn load_declared(&self) -> BTreeMap<String, Companions> {
        let mut result = BTreeMap::new();
        let v = self.raw().unwrap_or_default();
        for (id, data) in v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.is_object())
        {
            result.insert(
                id.clone(),
                KINDS
                    .into_iter()
                    .filter_map(|k| Some((k.to_owned(), self.path(data[k].as_str()?)?)))
                    .collect(),
            );
        }
        result
    }
    pub fn declared_companion(&self, id: &str, kind: &str) -> Option<PathBuf> {
        self.load_declared()
            .get(id)?
            .get(kind)
            .filter(|p| p.is_file())
            .cloned()
    }
    pub fn companions_for(&self, p: &Path) -> Companions {
        let id = model_id_from_stem(p.file_stem().and_then(|s| s.to_str()).unwrap_or_default());
        KINDS
            .into_iter()
            .filter_map(|k| {
                Some((
                    k.to_owned(),
                    self.declared_companion(id, k)
                        .or_else(|| find_colocated(p, k, self.assets))?,
                ))
            })
            .collect()
    }
    pub fn companions_for_model_id(&self, models: &Path, id: &str) -> Companions {
        staged_in(models, true)
            .iter()
            .find(|p| {
                model_id_from_stem(p.file_stem().and_then(|s| s.to_str()).unwrap_or_default()) == id
            })
            .map(|p| self.companions_for(p))
            .unwrap_or_default()
    }
    fn edit(&self, change: impl FnOnce(&mut Value) -> bool) -> io::Result<()> {
        let _guard = LOCK
            .lock()
            .map_err(|_| io::Error::other("declarations lock failed"))?;
        let mut v = self.raw()?;
        if change(&mut v) {
            atomic_text(&self.sideload_assets_path(), &format!("{v:#}\n"))?;
        }
        Ok(())
    }
    pub fn declare(&self, id: &str, kind: &str, value: &str) -> io::Result<()> {
        if !KINDS.contains(&kind) || self.path(value).is_none() {
            return Err(io::Error::other("invalid companion"));
        }
        self.edit(|v| {
            if !v[id].is_object() {
                v[id] = json!({});
            }
            v[id][kind] = json!(value);
            true
        })
    }
    pub fn forget(&self, id: &str) -> io::Result<()> {
        self.edit(|v| v.as_object_mut().and_then(|m| m.remove(id)).is_some())
    }
    pub fn adopt_beside(&self, src: &Path, id: &str) -> io::Result<Companions> {
        let mut found = Companions::new();
        for k in KINDS {
            if self.declared_companion(id, k).is_some() {
                continue;
            }
            if let Some(path) = find_colocated(src, k, self.assets) {
                let abs = path.canonicalize()?;
                self.declare(
                    id,
                    k,
                    abs.to_str()
                        .ok_or_else(|| io::Error::other("non-UTF8 companion path"))?,
                )?;
                found.insert(k.into(), path);
            }
        }
        Ok(found)
    }
}
crate::native::patterns::compiled!(MMPROJ_PATTERN, r#"(?i)(?:^|[-_.])mmproj(?:[-_.]|$)"#);

crate::native::patterns::compiled!(MTP_HEAD_PATTERN, r#"(?i)^mtp[-_.]"#);

crate::native::patterns::compiled!(SPLIT_PATTERN, r#"(?i)-\d{5}-of-\d{5}$"#);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_precision() {
        assert_eq!(name_base("X-UD-Q4_K_M-00001-of-00002.gguf"), "x");
        assert_eq!(name_base("mmproj-model-f16.gguf"), "");
        assert!(!is_companion_file("mtp-Solo.gguf", &[]));
        let paths = [
            "sub/X-Q4.gguf",
            "mmproj-X-f16.gguf",
            "sub/mmproj-X-bf16.gguf",
            "../mmproj-X-f16.gguf",
        ]
        .map(String::from);
        assert_eq!(pick_repo_companions(&paths, &paths[0])["mmproj"], paths[2]);
    }
}
